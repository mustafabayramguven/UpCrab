use crate::analytics::{compute_content_er, extract_hashtags};
use crate::crypto::Cipher;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    ContentItem, DailyInsightPoint, OAuthAccountSecret, OAuthAccountView, ParsedTarget, Platform,
    PlatformRuntimeConfig, PrivateInsightsReport, PrivateSummary, ProfileMetrics, ProfileReport,
    TargetKind,
};
use crate::providers::{make_cache_key, normalize_third_party_json, pick_str, ProviderHub};
use chrono::{Duration, Utc};

const GRAPH_BASE: &str = "https://graph.facebook.com/v21.0";

pub async fn inspect_official(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    _include_comments: bool,
    db: &Database,
    cipher: &Cipher,
) -> AppResult<ProfileReport> {
    if target.kind == TargetKind::Content {
        return Err(AppError::provider_config(
            "Meta Resmi Graph API tekil gönderi/Reels URL'sini doğrudan çözümlemez; Business Discovery yalnızca kullanıcı adı üzerinden çalışır.",
            Some("Profil kullanıcı adını (@kullanici) girin veya Ayarlar'dan Instagram için ScrapeCreators / RapidAPI / Apify seçin.".to_string()),
        ));
    }

    let (token, ig_user_id) = match (
        cfg.official_api_key.as_deref(),
        cfg.official_user_id.as_deref(),
    ) {
        (Some(t), Some(uid)) => (t.to_string(), uid.to_string()),
        _ => {
            if let Some(acc) = db
                .get_latest_oauth_for_platform(Platform::Instagram, cipher)
                .await?
            {
                (acc.access_token, acc.view.external_account_id)
            } else {
                return Err(AppError::provider_config(
                    "Instagram Resmi Graph API için Access Token ve IG Business User ID gerekli.",
                    Some("Ayarlar'dan Meta Access Token + IG User ID girin, Bağlı Hesaplar'dan OAuth ile bağlanın veya 3. parti sağlayıcı / Demo seçin.".to_string()),
                ));
            }
        }
    };

    let username = target
        .handle
        .as_deref()
        .unwrap_or(&target.target_id)
        .trim_start_matches('@');

    let fields = format!(
        "business_discovery.username({username}){{id,username,name,biography,website,followers_count,follows_count,media_count,profile_picture_url,media.limit(12){{id,caption,media_type,media_url,thumbnail_url,permalink,timestamp,like_count,comments_count}}}}"
    );

    let url = format!("{GRAPH_BASE}/{ig_user_id}");
    let req = hub
        .client
        .get(&url)
        .query(&[("fields", fields.as_str()), ("access_token", token.as_str())]);

    let json = hub
        .fetch_json_bounded(req, "Instagram Graph Business Discovery")
        .await?;

    let bd = json.get("business_discovery").ok_or_else(|| {
        AppError::not_found(format!(
            "@{username} profili bulunamadı veya İşletme/İçerik Üreticisi hesabı değil (kişisel hesaplar resmi API ile çekilemez)."
        ))
    })?;

    let followers = bd.get("followers_count").and_then(|v| v.as_u64());
    let following = bd.get("follows_count").and_then(|v| v.as_u64());
    let total_posts = bd.get("media_count").and_then(|v| v.as_u64());
    let handle = pick_str(bd, &["username"]).unwrap_or_else(|| username.to_string());
    let display_name = pick_str(bd, &["name"]).unwrap_or_else(|| handle.clone());

    let profile = ProfileMetrics {
        id: pick_str(bd, &["id"]).unwrap_or_else(|| handle.clone()),
        handle: handle.clone(),
        display_name,
        bio: pick_str(bd, &["biography"]).unwrap_or_default(),
        avatar_url: pick_str(bd, &["profile_picture_url"]),
        profile_url: format!("https://www.instagram.com/{handle}/"),
        verified: false,
        followers,
        following,
        total_views: None,
        total_posts,
        country: None,
        category: None,
    };

    let mut contents = Vec::new();
    if let Some(items) = bd.pointer("/media/data").and_then(|v| v.as_array()) {
        for (idx, m) in items.iter().enumerate() {
            let id = pick_str(m, &["id"]).unwrap_or_else(|| format!("ig_{idx}"));
            let caption = pick_str(m, &["caption"]).unwrap_or_default();
            let title: String = caption
                .lines()
                .next()
                .unwrap_or("Instagram Gönderisi")
                .chars()
                .take(72)
                .collect();
            let likes = m.get("like_count").and_then(|v| v.as_u64());
            let comments = m.get("comments_count").and_then(|v| v.as_u64());
            let media_type = pick_str(m, &["media_type"])
                .unwrap_or_else(|| "IMAGE".into())
                .to_lowercase();
            let normalized_type = match media_type.as_str() {
                "video" | "reels" => "reel",
                "carousel_album" => "carousel",
                _ => "post",
            };
            let hashtags = extract_hashtags(&caption);
            let er = compute_content_er(None, likes, comments, None, followers);

            contents.push(ContentItem {
                id: id.clone(),
                content_type: normalized_type.to_string(),
                title: if title.is_empty() {
                    format!("Gönderi #{}", idx + 1)
                } else {
                    title
                },
                caption,
                url: pick_str(m, &["permalink"])
                    .unwrap_or_else(|| format!("https://www.instagram.com/{handle}/")),
                thumbnail_url: pick_str(m, &["thumbnail_url", "media_url"]),
                published_at: pick_str(m, &["timestamp"]),
                duration_sec: None,
                views: None,
                likes,
                comments,
                shares: None,
                saves: None,
                hashtags,
                engagement_rate_pct: er,
            });
        }
    }

    Ok(ProfileReport {
        cache_key: make_cache_key(target),
        platform: Platform::Instagram,
        provider_used: "instagram_graph_v21".to_string(),
        is_demo: false,
        cached: false,
        fetched_at: Utc::now().to_rfc3339(),
        target: target.clone(),
        profile,
        analytics: Default::default(),
        contents,
        comments: vec![],
    })
}

pub async fn inspect_scrapecreators(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let api_key = cfg.third_party_api_key.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "Instagram ScrapeCreators API anahtarı tanımlı değil.",
            Some("Ayarlar sayfasından 3. Parti API anahtarınızı ekleyin.".to_string()),
        )
    })?;

    let (url, query): (&str, Vec<(&str, &str)>) = if target.kind == TargetKind::Content {
        (
            "https://api.scrapecreators.com/v1/instagram/post",
            vec![("url", target.original_url.as_str())],
        )
    } else {
        let h = target.handle.as_deref().unwrap_or(&target.target_id);
        (
            "https://api.scrapecreators.com/v1/instagram/profile",
            vec![("handle", h)],
        )
    };

    let req = hub.client.get(url).header("x-api-key", api_key).query(&query);
    let json = hub
        .fetch_json_bounded(req, "ScrapeCreators Instagram")
        .await?;
    Ok(normalize_third_party_json(
        target,
        &json,
        "scrapecreators_instagram",
        include_comments,
    ))
}

pub fn authorize_url(
    cfg: &PlatformRuntimeConfig,
    redirect_uri: &str,
    state: &str,
) -> AppResult<String> {
    let app_id = cfg.oauth_client_id.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "Instagram / Meta App ID ayarlanmamış.",
            Some("Ayarlar sayfasından Meta App ID ve App Secret bilgilerini girin.".to_string()),
        )
    })?;

    let mut url = url::Url::parse("https://www.facebook.com/v21.0/dialog/oauth")
        .map_err(|e| AppError::internal(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", app_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state)
        .append_pair(
            "scope",
            "instagram_basic,instagram_manage_insights,pages_show_list",
        )
        .append_pair("response_type", "code");
    Ok(url.to_string())
}

pub async fn exchange_code(
    hub: &ProviderHub,
    cfg: &PlatformRuntimeConfig,
    redirect_uri: &str,
    code: &str,
    db: &Database,
    cipher: &Cipher,
) -> AppResult<OAuthAccountView> {
    let app_id = cfg
        .oauth_client_id
        .as_deref()
        .ok_or_else(|| AppError::provider_config("Meta App ID eksik.", None))?;
    let app_secret = cfg
        .oauth_client_secret
        .as_deref()
        .ok_or_else(|| AppError::provider_config("Meta App Secret eksik.", None))?;

    let req = hub
        .client
        .get(format!("{GRAPH_BASE}/oauth/access_token"))
        .query(&[
            ("client_id", app_id),
            ("client_secret", app_secret),
            ("redirect_uri", redirect_uri),
            ("code", code),
        ]);
    let tok = hub.fetch_json_bounded(req, "Meta OAuth Token").await?;
    let short_token = tok
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::upstream("Meta access_token döndürmedi.", None))?
        .to_string();

    // Try upgrading to 60-day long-lived token
    let ll_req = hub
        .client
        .get(format!("{GRAPH_BASE}/oauth/access_token"))
        .query(&[
            ("grant_type", "fb_exchange_token"),
            ("client_id", app_id),
            ("client_secret", app_secret),
            ("fb_exchange_token", short_token.as_str()),
        ]);
    let (access_token, expires_in) = match hub.fetch_json_bounded(ll_req, "Meta Long-Lived Token").await {
        Ok(ll) => (
            ll.get("access_token")
                .and_then(|v| v.as_str())
                .unwrap_or(&short_token)
                .to_string(),
            ll.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(5_184_000),
        ),
        Err(_) => (short_token, 3600),
    };

    let pages_req = hub
        .client
        .get(format!("{GRAPH_BASE}/me/accounts"))
        .query(&[
            ("fields", "id,name,instagram_business_account{id,username,name}"),
            ("access_token", access_token.as_str()),
        ]);
    let pages_json = hub
        .fetch_json_bounded(pages_req, "Meta Connected Pages")
        .await?;

    let ig_acct = pages_json
        .get("data")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find_map(|page| page.get("instagram_business_account"))
        })
        .ok_or_else(|| {
            AppError::not_found(
                "Bağlı Facebook Sayfası üzerinde Instagram İşletme/İçerik Üreticisi hesabı bulunamadı.",
            )
        })?;

    let ext_id = pick_str(ig_acct, &["id"]).unwrap_or_else(|| "ig_me".into());
    let handle = pick_str(ig_acct, &["username"]).unwrap_or_else(|| ext_id.clone());
    let display_name = pick_str(ig_acct, &["name"]).unwrap_or_else(|| handle.clone());
    let expires_at = Some((Utc::now() + Duration::seconds(expires_in)).to_rfc3339());

    db.upsert_oauth_account(
        Platform::Instagram,
        ext_id,
        handle,
        display_name,
        access_token,
        None,
        "instagram_basic,instagram_manage_insights,pages_show_list".to_string(),
        false,
        expires_at,
        cipher,
    )
    .await
}

pub async fn fetch_private_insights(
    hub: &ProviderHub,
    account: &OAuthAccountSecret,
    days: u32,
) -> AppResult<PrivateInsightsReport> {
    let period = days.clamp(7, 30);
    let until = Utc::now().timestamp();
    let since = (Utc::now() - Duration::days(period as i64)).timestamp();
    let since_s = since.to_string();
    let until_s = until.to_string();

    let url = format!("{GRAPH_BASE}/{}/insights", account.view.external_account_id);
    let req = hub.client.get(&url).query(&[
        ("metric", "reach,follower_count"),
        ("period", "day"),
        ("since", since_s.as_str()),
        ("until", until_s.as_str()),
        ("access_token", account.access_token.as_str()),
    ]);
    let json = hub
        .fetch_json_bounded(req, "Instagram Account Insights")
        .await?;

    let mut reach_map = std::collections::BTreeMap::<String, (u64, i64)>::new();
    let mut sum_reach = 0u64;
    let mut net_followers = 0i64;

    if let Some(metrics) = json.get("data").and_then(|v| v.as_array()) {
        for m in metrics {
            let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(values) = m.get("values").and_then(|v| v.as_array()) {
                for v in values {
                    let date = v
                        .get("end_time")
                        .and_then(|x| x.as_str())
                        .map(|s| s.chars().take(10).collect::<String>())
                        .unwrap_or_default();
                    if date.is_empty() {
                        continue;
                    }
                    let val = v.get("value").and_then(|x| x.as_i64()).unwrap_or(0);
                    let entry = reach_map.entry(date).or_insert((0, 0));
                    if name == "reach" {
                        let u = val.max(0) as u64;
                        entry.0 = u;
                        sum_reach += u;
                    } else if name == "follower_count" {
                        entry.1 = val;
                        net_followers += val;
                    }
                }
            }
        }
    }

    let daily = reach_map
        .into_iter()
        .map(|(date, (reach, foll))| DailyInsightPoint {
            date,
            views: reach,
            reach,
            engagements: 0,
            net_followers: foll,
        })
        .collect();

    Ok(PrivateInsightsReport {
        account: account.view.clone(),
        period_days: period,
        provider_used: "instagram_graph_insights_v21".to_string(),
        is_demo: false,
        summary: PrivateSummary {
            reach: sum_reach,
            impressions: sum_reach,
            watch_time_minutes: 0,
            profile_views: 0,
            saves: 0,
            net_followers,
        },
        daily,
        top_regions: vec![],
    })
}
