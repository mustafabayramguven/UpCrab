use crate::analytics::{compute_content_er, extract_hashtags};
use crate::crypto::Cipher;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    ContentItem, DailyInsightPoint, OAuthAccountSecret, OAuthAccountView, ParsedTarget, Platform,
    PlatformRuntimeConfig, PrivateInsightsReport, PrivateSummary, ProfileMetrics, ProfileReport,
    TargetKind,
};
use crate::providers::{make_cache_key, normalize_third_party_json, pick_str, pick_u64, ProviderHub};
use chrono::{DateTime, Duration, Utc};

pub async fn inspect_official(
    hub: &ProviderHub,
    target: &ParsedTarget,
    db: &Database,
    cipher: &Cipher,
) -> AppResult<ProfileReport> {
    let account = db
        .get_latest_oauth_for_platform(Platform::Tiktok, cipher)
        .await?
        .ok_or_else(|| {
            AppError::provider_config(
                "TikTok Resmi Display API v2 yalnızca OAuth ile bağlanan kendi hesabınızın verilerini sunar.",
                Some("Başka profilleri çekmek için Ayarlar'dan TikTok sağlayıcısını ScrapeCreators / RapidAPI / Apify veya Demo moduna geçirin; kendi hesabınız için Bağlı Hesaplar sekmesinden OAuth bağlayın.".to_string()),
            )
        })?;

    let req_handle = target
        .handle
        .as_deref()
        .unwrap_or(&target.target_id)
        .trim_start_matches('@')
        .to_ascii_lowercase();
    let own_handle = account.view.handle.trim_start_matches('@').to_ascii_lowercase();

    if !req_handle.is_empty() && !own_handle.is_empty() && req_handle != own_handle {
        return Err(AppError::provider_config(
            format!(
                "TikTok Resmi Display API v2 harici hesapları (@{req_handle}) sorgulamaya izin vermez (yalnızca yetkili kendi hesabınız @{own_handle} çekilebilir)."
            ),
            Some("Herhangi bir TikTok profilini analiz etmek için Ayarlar'dan TikTok sağlayıcısını ScrapeCreators, RapidAPI, Apify veya Demo olarak değiştirin.".to_string()),
        ));
    }

    let (profile, contents) = fetch_own_user_and_videos(hub, &account.access_token).await?;

    Ok(ProfileReport {
        cache_key: make_cache_key(target),
        platform: Platform::Tiktok,
        provider_used: "tiktok_display_api_v2".to_string(),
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

async fn fetch_own_user_and_videos(
    hub: &ProviderHub,
    access_token: &str,
) -> AppResult<(ProfileMetrics, Vec<ContentItem>)> {
    let user_req = hub
        .client
        .get("https://open.tiktokapis.com/v2/user/info/")
        .bearer_auth(access_token)
        .query(&[(
            "fields",
            "open_id,union_id,avatar_url,display_name,bio_description,profile_deep_link,is_verified,follower_count,following_count,likes_count,video_count,username",
        )]);
    let ujson = hub.fetch_json_bounded(user_req, "TikTok User Info").await?;
    let user = ujson
        .pointer("/data/user")
        .ok_or_else(|| AppError::upstream("TikTok kullanıcı bilgisi alınamadı.", None))?;

    let handle = pick_str(user, &["username", "display_name"]).unwrap_or_else(|| "tiktok_user".into());
    let followers = pick_u64(user, &["follower_count"]);
    let profile = ProfileMetrics {
        id: pick_str(user, &["open_id", "union_id"]).unwrap_or_else(|| handle.clone()),
        handle: handle.clone(),
        display_name: pick_str(user, &["display_name"]).unwrap_or_else(|| handle.clone()),
        bio: pick_str(user, &["bio_description"]).unwrap_or_default(),
        avatar_url: pick_str(user, &["avatar_url"]),
        profile_url: pick_str(user, &["profile_deep_link"])
            .unwrap_or_else(|| format!("https://www.tiktok.com/@{handle}")),
        verified: user
            .get("is_verified")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        followers,
        following: pick_u64(user, &["following_count"]),
        total_views: pick_u64(user, &["likes_count"]),
        total_posts: pick_u64(user, &["video_count"]),
        country: None,
        category: None,
    };

    let vid_req = hub
        .client
        .post("https://open.tiktokapis.com/v2/video/list/")
        .bearer_auth(access_token)
        .query(&[(
            "fields",
            "id,title,cover_image_url,share_url,video_description,duration,create_time,like_count,comment_count,share_count,view_count",
        )])
        .json(&serde_json::json!({ "max_count": 15 }));

    let mut contents = Vec::new();
    if let Ok(vjson) = hub.fetch_json_bounded(vid_req, "TikTok Video List").await {
        if let Some(videos) = vjson.pointer("/data/videos").and_then(|v| v.as_array()) {
            for (idx, v) in videos.iter().enumerate() {
                let id = pick_str(v, &["id"]).unwrap_or_else(|| format!("tt_{idx}"));
                let caption = pick_str(v, &["video_description", "title"]).unwrap_or_default();
                let title = pick_str(v, &["title"]).unwrap_or_else(|| {
                    caption.lines().next().unwrap_or("TikTok Videosu").chars().take(72).collect()
                });
                let views = pick_u64(v, &["view_count"]);
                let likes = pick_u64(v, &["like_count"]);
                let comments = pick_u64(v, &["comment_count"]);
                let shares = pick_u64(v, &["share_count"]);
                let published_at = v
                    .get("create_time")
                    .and_then(|t| t.as_i64())
                    .and_then(|ts| DateTime::from_timestamp(ts, 0))
                    .map(|dt| dt.to_rfc3339());
                let er = compute_content_er(views, likes, comments, shares, followers);

                contents.push(ContentItem {
                    id: id.clone(),
                    content_type: "tiktok".to_string(),
                    title,
                    hashtags: extract_hashtags(&caption),
                    caption,
                    url: pick_str(v, &["share_url"])
                        .unwrap_or_else(|| format!("https://www.tiktok.com/@{handle}/video/{id}")),
                    thumbnail_url: pick_str(v, &["cover_image_url"]),
                    published_at,
                    duration_sec: pick_u64(v, &["duration"]),
                    views,
                    likes,
                    comments,
                    shares,
                    saves: None,
                    engagement_rate_pct: er,
                });
            }
        }
    }

    Ok((profile, contents))
}

pub async fn inspect_scrapecreators(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let api_key = cfg.third_party_api_key.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "TikTok ScrapeCreators API anahtarı tanımlı değil.",
            Some("Ayarlar sayfasından 3. Parti API anahtarınızı ekleyin.".to_string()),
        )
    })?;

    if target.kind == TargetKind::Content {
        let req = hub
            .client
            .get("https://api.scrapecreators.com/v1/tiktok/video")
            .header("x-api-key", api_key)
            .query(&[("url", target.original_url.as_str())]);
        let json = hub
            .fetch_json_bounded(req, "ScrapeCreators TikTok Video")
            .await?;
        return Ok(normalize_third_party_json(
            target,
            &json,
            "scrapecreators_tiktok",
            include_comments,
        ));
    }

    let handle = target
        .handle
        .as_deref()
        .unwrap_or(&target.target_id)
        .trim_start_matches('@');
    let p_req = hub
        .client
        .get("https://api.scrapecreators.com/v1/tiktok/profile")
        .header("x-api-key", api_key)
        .query(&[("handle", handle)]);
    let mut p_json = hub
        .fetch_json_bounded(p_req, "ScrapeCreators TikTok Profile")
        .await?;

    // Best-effort fetch recent videos list to enrich analytics
    let v_req = hub
        .client
        .get("https://api.scrapecreators.com/v1/tiktok/profile/videos")
        .header("x-api-key", api_key)
        .query(&[("handle", handle)]);
    if let Ok(v_json) = hub.fetch_json_bounded(v_req, "ScrapeCreators TikTok Videos").await {
        if let Some(arr) = v_json
            .get("aweme_list")
            .or_else(|| v_json.get("videos"))
            .or_else(|| v_json.get("items"))
            .cloned()
        {
            if let Some(obj) = p_json.as_object_mut() {
                obj.insert("videos".to_string(), arr);
            }
        }
    }

    Ok(normalize_third_party_json(
        target,
        &p_json,
        "scrapecreators_tiktok",
        include_comments,
    ))
}

pub fn authorize_url(
    cfg: &PlatformRuntimeConfig,
    redirect_uri: &str,
    state: &str,
    code_challenge: &str,
) -> AppResult<String> {
    let client_key = cfg.oauth_client_id.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "TikTok Client Key ayarlanmamış.",
            Some("Ayarlar sayfasından TikTok Client Key ve Client Secret girin.".to_string()),
        )
    })?;

    let mut url = url::Url::parse("https://www.tiktok.com/v2/auth/authorize/")
        .map_err(|e| AppError::internal(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_key", client_key)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "user.info.basic,user.info.profile,user.info.stats,video.list")
        .append_pair("state", state)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256");
    Ok(url.to_string())
}

pub async fn exchange_code(
    hub: &ProviderHub,
    cfg: &PlatformRuntimeConfig,
    redirect_uri: &str,
    code: &str,
    code_verifier: &str,
    db: &Database,
    cipher: &Cipher,
) -> AppResult<OAuthAccountView> {
    let client_key = cfg
        .oauth_client_id
        .as_deref()
        .ok_or_else(|| AppError::provider_config("TikTok Client Key eksik.", None))?;
    let client_secret = cfg
        .oauth_client_secret
        .as_deref()
        .ok_or_else(|| AppError::provider_config("TikTok Client Secret eksik.", None))?;

    let req = hub
        .client
        .post("https://open.tiktokapis.com/v2/oauth/token/")
        .form(&[
            ("client_key", client_key),
            ("client_secret", client_secret),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri),
            ("code_verifier", code_verifier),
        ]);
    let tok = hub.fetch_json_bounded(req, "TikTok OAuth Token").await?;
    let access_token = tok
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::upstream("TikTok access_token döndürmedi.", None))?
        .to_string();
    let refresh_token = tok
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let expires_in = tok.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(86400);
    let expires_at = Some((Utc::now() + Duration::seconds(expires_in)).to_rfc3339());
    let scopes = tok
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("user.info.basic,user.info.stats,video.list")
        .to_string();

    let (profile, _) = fetch_own_user_and_videos(hub, &access_token).await?;

    db.upsert_oauth_account(
        Platform::Tiktok,
        profile.id,
        profile.handle,
        profile.display_name,
        access_token,
        refresh_token,
        scopes,
        false,
        expires_at,
        cipher,
    )
    .await
}

async fn refresh_token_if_needed(
    hub: &ProviderHub,
    account: &OAuthAccountSecret,
    cfg: &PlatformRuntimeConfig,
    db: &Database,
    cipher: &Cipher,
) -> AppResult<String> {
    let needs_refresh = account
        .view
        .expires_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc) <= Utc::now() + Duration::minutes(5))
        .unwrap_or(false);

    if !needs_refresh {
        return Ok(account.access_token.clone());
    }

    let (Some(refresh_tok), Some(ckey), Some(csec)) = (
        account.refresh_token.as_deref(),
        cfg.oauth_client_id.as_deref(),
        cfg.oauth_client_secret.as_deref(),
    ) else {
        return Ok(account.access_token.clone());
    };

    let req = hub
        .client
        .post("https://open.tiktokapis.com/v2/oauth/token/")
        .form(&[
            ("client_key", ckey),
            ("client_secret", csec),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_tok),
        ]);
    let json = hub.fetch_json_bounded(req, "TikTok Token Refresh").await?;
    let new_access = json
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::upstream("TikTok token yenileme başarısız.", None))?
        .to_string();
    let new_refresh = json.get("refresh_token").and_then(|v| v.as_str());
    let exp = json.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(86400);
    let expires_at = Some((Utc::now() + Duration::seconds(exp)).to_rfc3339());
    db.update_oauth_tokens(&account.view.id, &new_access, new_refresh, expires_at, cipher)
        .await?;
    Ok(new_access)
}

pub async fn fetch_private_insights(
    hub: &ProviderHub,
    account: &OAuthAccountSecret,
    cfg: &PlatformRuntimeConfig,
    days: u32,
    db: &Database,
    cipher: &Cipher,
) -> AppResult<PrivateInsightsReport> {
    let token = refresh_token_if_needed(hub, account, cfg, db, cipher).await?;
    let (_profile, contents) = fetch_own_user_and_videos(hub, &token).await?;
    let period = days.clamp(7, 90);

    let mut by_day = std::collections::BTreeMap::<String, (u64, u64)>::new();
    let mut sum_views = 0u64;

    for c in &contents {
        let views = c.views.unwrap_or(0);
        let eng = c.likes.unwrap_or(0) + c.comments.unwrap_or(0) + c.shares.unwrap_or(0);
        sum_views += views;
        if let Some(date) = c.published_at.as_deref().map(|s| s.chars().take(10).collect::<String>()) {
            let entry = by_day.entry(date).or_insert((0, 0));
            entry.0 += views;
            entry.1 += eng;
        }
    }

    let daily = by_day
        .into_iter()
        .map(|(date, (views, engagements))| DailyInsightPoint {
            date,
            views,
            reach: views,
            engagements,
            net_followers: 0,
        })
        .collect();

    Ok(PrivateInsightsReport {
        account: account.view.clone(),
        period_days: period,
        provider_used: "tiktok_display_api_v2".to_string(),
        is_demo: false,
        summary: PrivateSummary {
            reach: sum_views,
            impressions: sum_views,
            watch_time_minutes: 0,
            profile_views: 0,
            saves: 0,
            net_followers: 0,
        },
        daily,
        top_regions: vec![],
    })
}
