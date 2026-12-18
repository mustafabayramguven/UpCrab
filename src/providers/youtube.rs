use crate::analytics::{compute_content_er, extract_hashtags, parse_iso8601_duration, score_comment_sentiment};
use crate::crypto::Cipher;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    CommentItem, ContentItem, DailyInsightPoint, OAuthAccountSecret, OAuthAccountView,
    ParsedTarget, Platform, PlatformRuntimeConfig, PrivateInsightsReport, PrivateSummary,
    ProfileMetrics, ProfileReport, RegionMetric, TargetKind,
};
use crate::providers::{make_cache_key, normalize_third_party_json, pick_str, ProviderHub};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

pub async fn inspect_official(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let api_key = cfg.official_api_key.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "YouTube Resmi Data API v3 anahtarı tanımlı değil.",
            Some("Ayarlar sayfasından YouTube API Key girin veya sağlayıcıyı Demo / 3. Parti moda alın.".to_string()),
        )
    })?;

    let mut focus_video: Option<ContentItem> = None;
    let channel_item = if target.kind == TargetKind::Content {
        let vid_url = "https://www.googleapis.com/youtube/v3/videos";
        let req = hub.client.get(vid_url).query(&[
            ("part", "snippet,statistics,contentDetails"),
            ("id", target.target_id.as_str()),
            ("key", api_key),
        ]);
        let vjson = hub.fetch_json_bounded(req, "YouTube Videos API").await?;
        let vnode = vjson
            .get("items")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .ok_or_else(|| AppError::not_found("Belirtilen YouTube videosu bulunamadı."))?;

        let channel_id = vnode
            .pointer("/snippet/channelId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::upstream("Video kanal kimliği alınamadı.", None))?;

        focus_video = Some(parse_yt_video_node(vnode, None));
        fetch_channel_by_id(hub, api_key, channel_id).await?
    } else if target.target_id.starts_with("UC") && target.target_id.len() >= 20 {
        fetch_channel_by_id(hub, api_key, &target.target_id).await?
    } else {
        let handle = target.handle.as_deref().unwrap_or(&target.target_id);
        let handle_param = format!("@{}", handle.trim_start_matches('@'));
        let req = hub
            .client
            .get("https://www.googleapis.com/youtube/v3/channels")
            .query(&[
                ("part", "snippet,statistics,contentDetails"),
                ("forHandle", handle_param.as_str()),
                ("key", api_key),
            ]);
        let cjson = hub.fetch_json_bounded(req, "YouTube Channels API").await?;
        if let Some(first) = cjson
            .get("items")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .cloned()
        {
            first
        } else {
            // Fallback search by channel name
            let sreq = hub
                .client
                .get("https://www.googleapis.com/youtube/v3/search")
                .query(&[
                    ("part", "snippet"),
                    ("type", "channel"),
                    ("maxResults", "1"),
                    ("q", handle),
                    ("key", api_key),
                ]);
            let sjson = hub.fetch_json_bounded(sreq, "YouTube Search API").await?;
            let cid = sjson
                .pointer("/items/0/snippet/channelId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    AppError::not_found(format!("YouTube kanalı bulunamadı: @{handle}"))
                })?;
            fetch_channel_by_id(hub, api_key, cid).await?
        }
    };

    let channel_id = channel_item
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or(&target.target_id)
        .to_string();
    let snippet = channel_item.get("snippet").unwrap_or(&Value::Null);
    let stats = channel_item.get("statistics").unwrap_or(&Value::Null);

    let followers = stats
        .get("subscriberCount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok());
    let total_views = stats
        .get("viewCount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok());
    let total_posts = stats
        .get("videoCount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok());

    let custom_url = snippet
        .get("customUrl")
        .and_then(|v| v.as_str())
        .unwrap_or(&channel_id)
        .trim_start_matches('@')
        .to_string();
    let display_name = snippet
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or(&custom_url)
        .to_string();

    let avatar_url = snippet
        .pointer("/thumbnails/high/url")
        .or_else(|| snippet.pointer("/thumbnails/medium/url"))
        .or_else(|| snippet.pointer("/thumbnails/default/url"))
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let profile = ProfileMetrics {
        id: channel_id.clone(),
        handle: custom_url.clone(),
        display_name,
        bio: snippet
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        avatar_url,
        profile_url: format!("https://www.youtube.com/channel/{channel_id}"),
        verified: false,
        followers,
        following: None,
        total_views,
        total_posts,
        country: snippet
            .get("country")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        category: None,
    };

    // Quota-efficient playlistItems -> batch videos
    let mut contents = Vec::new();
    if let Some(fv) = focus_video {
        contents.push(fv);
    }

    if let Some(uploads_playlist) = channel_item
        .pointer("/contentDetails/relatedPlaylists/uploads")
        .and_then(|v| v.as_str())
    {
        let pl_req = hub
            .client
            .get("https://www.googleapis.com/youtube/v3/playlistItems")
            .query(&[
                ("part", "contentDetails"),
                ("playlistId", uploads_playlist),
                ("maxResults", "15"),
                ("key", api_key),
            ]);
        if let Ok(pl_json) = hub.fetch_json_bounded(pl_req, "YouTube PlaylistItems").await {
            let ids: Vec<String> = pl_json
                .get("items")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            item.pointer("/contentDetails/videoId")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();

            if !ids.is_empty() {
                let joined = ids.join(",");
                let v_req = hub
                    .client
                    .get("https://www.googleapis.com/youtube/v3/videos")
                    .query(&[
                        ("part", "snippet,statistics,contentDetails"),
                        ("id", joined.as_str()),
                        ("key", api_key),
                    ]);
                if let Ok(v_json) = hub.fetch_json_bounded(v_req, "YouTube Videos Batch").await {
                    if let Some(items) = v_json.get("items").and_then(|v| v.as_array()) {
                        for node in items {
                            let parsed = parse_yt_video_node(node, followers);
                            if !contents.iter().any(|c| c.id == parsed.id) {
                                contents.push(parsed);
                            }
                        }
                    }
                }
            }
        }
    }

    let mut comments = Vec::new();
    if include_comments {
        let comment_vid = if target.kind == TargetKind::Content {
            Some(target.target_id.as_str())
        } else {
            contents.first().map(|c| c.id.as_str())
        };
        if let Some(vid) = comment_vid {
            let c_req = hub
                .client
                .get("https://www.googleapis.com/youtube/v3/commentThreads")
                .query(&[
                    ("part", "snippet"),
                    ("videoId", vid),
                    ("maxResults", "25"),
                    ("order", "relevance"),
                    ("textFormat", "plainText"),
                    ("key", api_key),
                ]);
            if let Ok(cjson) = hub.fetch_json_bounded(c_req, "YouTube Comments").await {
                if let Some(items) = cjson.get("items").and_then(|v| v.as_array()) {
                    for item in items {
                        let top = item.pointer("/snippet/topLevelComment/snippet").unwrap_or(&Value::Null);
                        let text = top
                            .get("textDisplay")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if text.is_empty() {
                            continue;
                        }
                        comments.push(CommentItem {
                            id: item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            author: top
                                .get("authorDisplayName")
                                .and_then(|v| v.as_str())
                                .unwrap_or("İzleyici")
                                .to_string(),
                            sentiment: score_comment_sentiment(&text).to_string(),
                            text,
                            likes: top.get("likeCount").and_then(|v| v.as_u64()).unwrap_or(0),
                            published_at: top
                                .get("publishedAt")
                                .and_then(|v| v.as_str())
                                .map(str::to_string),
                        });
                    }
                }
            }
        }
    }

    Ok(ProfileReport {
        cache_key: make_cache_key(target),
        platform: Platform::Youtube,
        provider_used: "youtube_official_v3".to_string(),
        is_demo: false,
        cached: false,
        fetched_at: Utc::now().to_rfc3339(),
        target: target.clone(),
        profile,
        analytics: Default::default(),
        contents,
        comments,
    })
}

async fn fetch_channel_by_id(
    hub: &ProviderHub,
    api_key: &str,
    channel_id: &str,
) -> AppResult<Value> {
    let req = hub
        .client
        .get("https://www.googleapis.com/youtube/v3/channels")
        .query(&[
            ("part", "snippet,statistics,contentDetails"),
            ("id", channel_id),
            ("key", api_key),
        ]);
    let json = hub.fetch_json_bounded(req, "YouTube Channels API").await?;
    json.get("items")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .cloned()
        .ok_or_else(|| AppError::not_found("YouTube kanalı bulunamadı."))
}

fn parse_yt_video_node(node: &Value, followers: Option<u64>) -> ContentItem {
    let id = node.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let snippet = node.get("snippet").unwrap_or(&Value::Null);
    let stats = node.get("statistics").unwrap_or(&Value::Null);
    let content_details = node.get("contentDetails").unwrap_or(&Value::Null);

    let title = snippet
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("YouTube Videosu")
        .to_string();
    let caption = snippet
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let duration_sec = content_details
        .get("duration")
        .and_then(|v| v.as_str())
        .and_then(parse_iso8601_duration);

    let views = stats
        .get("viewCount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok());
    let likes = stats
        .get("likeCount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok());
    let comments = stats
        .get("commentCount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok());

    let mut hashtags = extract_hashtags(&format!("{title} {caption}"));
    if let Some(tags) = snippet.get("tags").and_then(|v| v.as_array()) {
        for t in tags.iter().take(6) {
            if let Some(s) = t.as_str() {
                let norm = format!("#{}", s.trim().replace(' ', "_").to_lowercase());
                if !hashtags.contains(&norm) {
                    hashtags.push(norm);
                }
            }
        }
    }

    let content_type = if duration_sec.map(|d| d <= 61).unwrap_or(false) {
        "short".to_string()
    } else {
        "video".to_string()
    };

    let er = compute_content_er(views, likes, comments, None, followers);

    ContentItem {
        id: id.clone(),
        content_type,
        title,
        caption,
        url: format!("https://www.youtube.com/watch?v={id}"),
        thumbnail_url: snippet
            .pointer("/thumbnails/high/url")
            .or_else(|| snippet.pointer("/thumbnails/medium/url"))
            .and_then(|v| v.as_str())
            .map(str::to_string),
        published_at: snippet
            .get("publishedAt")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        duration_sec,
        views,
        likes,
        comments,
        shares: None,
        saves: None,
        hashtags,
        engagement_rate_pct: er,
    }
}

pub async fn inspect_scrapecreators(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let api_key = cfg.third_party_api_key.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "YouTube ScrapeCreators API anahtarı tanımlı değil.",
            Some("Ayarlar sayfasından 3. Parti API anahtarınızı ekleyin.".to_string()),
        )
    })?;

    let (url, query): (&str, Vec<(&str, &str)>) = if target.kind == TargetKind::Content {
        (
            "https://api.scrapecreators.com/v1/youtube/video",
            vec![("url", target.original_url.as_str())],
        )
    } else if target.target_id.starts_with("UC") {
        (
            "https://api.scrapecreators.com/v1/youtube/channel",
            vec![("channelId", target.target_id.as_str())],
        )
    } else {
        let h = target.handle.as_deref().unwrap_or(&target.target_id);
        (
            "https://api.scrapecreators.com/v1/youtube/channel",
            vec![("handle", h)],
        )
    };

    let req = hub.client.get(url).header("x-api-key", api_key).query(&query);
    let json = hub
        .fetch_json_bounded(req, "ScrapeCreators YouTube")
        .await?;
    Ok(normalize_third_party_json(
        target,
        &json,
        "scrapecreators_youtube",
        include_comments,
    ))
}

pub fn authorize_url(
    cfg: &PlatformRuntimeConfig,
    redirect_uri: &str,
    state: &str,
    code_challenge: &str,
) -> AppResult<String> {
    let client_id = cfg.oauth_client_id.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "YouTube OAuth Client ID ayarlanmamış.",
            Some("Ayarlar sayfasından Google OAuth Client ID ve Client Secret ekleyin.".to_string()),
        )
    })?;

    let mut url = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
        .map_err(|e| AppError::internal(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair(
            "scope",
            "https://www.googleapis.com/auth/youtube.readonly https://www.googleapis.com/auth/yt-analytics.readonly",
        )
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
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
    let client_id = cfg
        .oauth_client_id
        .as_deref()
        .ok_or_else(|| AppError::provider_config("YouTube OAuth Client ID eksik.", None))?;
    let client_secret = cfg
        .oauth_client_secret
        .as_deref()
        .ok_or_else(|| AppError::provider_config("YouTube OAuth Client Secret eksik.", None))?;

    let req = hub.client.post("https://oauth2.googleapis.com/token").form(&[
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("code", code),
        ("code_verifier", code_verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect_uri),
    ]);
    let tok = hub.fetch_json_bounded(req, "Google OAuth Token").await?;
    let access_token = tok
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::upstream("Google access_token döndürmedi.", None))?
        .to_string();
    let refresh_token = tok
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let expires_in = tok.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(3600);
    let expires_at = Some((Utc::now() + Duration::seconds(expires_in)).to_rfc3339());
    let scopes = tok
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("youtube.readonly yt-analytics.readonly")
        .to_string();

    let ch_req = hub
        .client
        .get("https://www.googleapis.com/youtube/v3/channels")
        .query(&[("part", "snippet"), ("mine", "true")])
        .bearer_auth(&access_token);
    let ch_json = hub
        .fetch_json_bounded(ch_req, "YouTube Mine Channel")
        .await?;
    let item = ch_json
        .get("items")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| AppError::not_found("Bu Google hesabına bağlı YouTube kanalı bulunamadı."))?;

    let ext_id = item
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("mine")
        .to_string();
    let snippet = item.get("snippet").unwrap_or(&Value::Null);
    let display_name = pick_str(snippet, &["title"]).unwrap_or_else(|| "YouTube Kanalım".into());
    let handle = pick_str(snippet, &["customUrl"])
        .unwrap_or_else(|| ext_id.clone())
        .trim_start_matches('@')
        .to_string();

    db.upsert_oauth_account(
        Platform::Youtube,
        ext_id,
        handle,
        display_name,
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
        .map(|dt| dt.with_timezone(&Utc) <= Utc::now() + Duration::minutes(2))
        .unwrap_or(false);

    if !needs_refresh {
        return Ok(account.access_token.clone());
    }

    let (Some(refresh_tok), Some(cid), Some(csec)) = (
        account.refresh_token.as_deref(),
        cfg.oauth_client_id.as_deref(),
        cfg.oauth_client_secret.as_deref(),
    ) else {
        return Ok(account.access_token.clone());
    };

    let req = hub.client.post("https://oauth2.googleapis.com/token").form(&[
        ("client_id", cid),
        ("client_secret", csec),
        ("refresh_token", refresh_tok),
        ("grant_type", "refresh_token"),
    ]);
    let json = hub.fetch_json_bounded(req, "Google Token Refresh").await?;
    let new_access = json
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::upstream("Google token yenileme başarısız.", None))?
        .to_string();
    let exp = json.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(3600);
    let expires_at = Some((Utc::now() + Duration::seconds(exp)).to_rfc3339());
    db.update_oauth_tokens(&account.view.id, &new_access, None, expires_at, cipher)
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
    let period = days.clamp(7, 90);
    let end_date = Utc::now().date_naive();
    let start_date = end_date - Duration::days(period as i64 - 1);
    let start_s = start_date.format("%Y-%m-%d").to_string();
    let end_s = end_date.format("%Y-%m-%d").to_string();

    let req = hub
        .client
        .get("https://youtubeanalytics.googleapis.com/v2/reports")
        .bearer_auth(&token)
        .query(&[
            ("ids", "channel==MINE"),
            ("startDate", start_s.as_str()),
            ("endDate", end_s.as_str()),
            (
                "metrics",
                "views,estimatedMinutesWatched,likes,comments,subscribersGained,subscribersLost",
            ),
            ("dimensions", "day"),
            ("sort", "day"),
        ]);
    let json = hub
        .fetch_json_bounded(req, "YouTube Analytics API")
        .await?;

    let mut daily = Vec::new();
    let mut sum_views = 0u64;
    let mut sum_watch = 0u64;
    let mut net_followers = 0i64;

    if let Some(rows) = json.get("rows").and_then(|v| v.as_array()) {
        for r in rows {
            let arr = match r.as_array() {
                Some(a) if a.len() >= 7 => a,
                _ => continue,
            };
            let date = arr[0].as_str().unwrap_or("").to_string();
            let views = arr[1].as_u64().unwrap_or(0);
            let watch_min = arr[2].as_u64().unwrap_or(0);
            let likes = arr[3].as_u64().unwrap_or(0);
            let comments = arr[4].as_u64().unwrap_or(0);
            let gained = arr[5].as_i64().unwrap_or(0);
            let lost = arr[6].as_i64().unwrap_or(0);
            let net = gained - lost;

            sum_views += views;
            sum_watch += watch_min;
            net_followers += net;

            daily.push(DailyInsightPoint {
                date,
                views,
                reach: views,
                engagements: likes + comments,
                net_followers: net,
            });
        }
    }

    // Top regions
    let reg_req = hub
        .client
        .get("https://youtubeanalytics.googleapis.com/v2/reports")
        .bearer_auth(&token)
        .query(&[
            ("ids", "channel==MINE"),
            ("startDate", start_s.as_str()),
            ("endDate", end_s.as_str()),
            ("metrics", "views"),
            ("dimensions", "country"),
            ("sort", "-views"),
            ("maxResults", "5"),
        ]);
    let mut top_regions = Vec::new();
    if let Ok(rjson) = hub.fetch_json_bounded(reg_req, "YouTube Analytics Country").await {
        if let Some(rows) = rjson.get("rows").and_then(|v| v.as_array()) {
            for r in rows {
                if let Some(arr) = r.as_array() {
                    if arr.len() >= 2 {
                        let region = arr[0].as_str().unwrap_or("").to_string();
                        let views = arr[1].as_u64().unwrap_or(0);
                        let share_pct = if sum_views > 0 {
                            ((views as f64 / sum_views as f64) * 1000.0).round() / 10.0
                        } else {
                            0.0
                        };
                        top_regions.push(RegionMetric {
                            region,
                            views,
                            share_pct,
                        });
                    }
                }
            }
        }
    }

    Ok(PrivateInsightsReport {
        account: account.view.clone(),
        period_days: period,
        provider_used: "youtube_analytics_v2".to_string(),
        is_demo: false,
        summary: PrivateSummary {
            reach: sum_views,
            impressions: sum_views,
            watch_time_minutes: sum_watch,
            profile_views: 0,
            saves: 0,
            net_followers,
        },
        daily,
        top_regions,
    })
}
