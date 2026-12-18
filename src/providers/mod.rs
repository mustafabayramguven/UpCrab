pub mod demo;
pub mod instagram;
pub mod tiktok;
pub mod youtube;

use crate::analytics::{compute_analytics, compute_content_er, extract_hashtags, score_comment_sentiment};
use crate::config::AppConfig;
use crate::crypto::Cipher;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    CommentItem, ContentItem, OAuthAccountSecret, OAuthAccountView, ParsedTarget, Platform,
    PlatformRuntimeConfig, PrivateInsightsReport, ProfileMetrics, ProfileReport, ProviderMode,
};
use chrono::{DateTime, Utc};
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024; // 4 MB RAM safety cap

#[derive(Clone)]
pub struct ProviderHub {
    pub client: Client,
    pub config: Arc<AppConfig>,
    upstream_limit: Arc<Semaphore>,
}

impl ProviderHub {
    pub fn new(config: Arc<AppConfig>) -> AppResult<Self> {
        let client = Client::builder()
            .pool_max_idle_per_host(4)
            .timeout(Duration::from_secs(18))
            .connect_timeout(Duration::from_secs(8))
            .user_agent("SosyalPulse/0.1 (Oracle-1GB-VPS)")
            .build()
            .map_err(|e| AppError::internal(format!("HTTP istemcisi başlatılamadı: {e}")))?;

        let permits = config.max_concurrent_upstream.max(1);
        Ok(Self {
            client,
            config,
            upstream_limit: Arc::new(Semaphore::new(permits)),
        })
    }

    pub async fn fetch_json_bounded(
        &self,
        req: RequestBuilder,
        provider_label: &str,
    ) -> AppResult<Value> {
        let _permit = self
            .upstream_limit
            .acquire()
            .await
            .map_err(|_| AppError::internal("Eşzamanlı istek kilidi alınamadı"))?;

        let mut resp = req.send().await.map_err(|e| {
            AppError::upstream(
                format!("{provider_label} API isteği başarısız oldu: {e}"),
                Some("Ağ bağlantısını, API anahtarını ve sunucu adresini kontrol edin.".to_string()),
            )
        })?;

        let status = resp.status();
        let mut buf: Vec<u8> = Vec::with_capacity(8192);
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            AppError::upstream(format!("{provider_label} yanıtı okunamadı: {e}"), None)
        })? {
            if buf.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(AppError::upstream(
                    format!("{provider_label} yanıtı 4 MB bellek sınırını aştı."),
                    Some("1 GB VPS bellek koruması nedeniyle büyük yanıtlar reddedilir.".to_string()),
                ));
            }
            buf.extend_from_slice(&chunk);
        }

        let body_text = String::from_utf8_lossy(&buf).to_string();
        if status.as_u16() == 429 {
            return Err(AppError::rate_limited(
                format!("{provider_label} hız sınırına (429 Rate Limit) takıldı."),
                Some("Bir süre bekleyin veya Ayarlar bölümünden alternatif sağlayıcı seçin.".to_string()),
            ));
        }
        if status.as_u16() == 401 || status.as_u16() == 403 {
            let preview: String = body_text.chars().take(240).collect();
            return Err(AppError::provider_config(
                format!("{provider_label} yetkilendirme hatası ({status}): {preview}"),
                Some("API anahtarınızı, erişim izinlerinizi veya kota durumunuzu kontrol edin.".to_string()),
            ));
        }
        if !status.is_success() {
            let preview: String = body_text.chars().take(260).collect();
            return Err(AppError::upstream(
                format!("{provider_label} hata döndürdü ({status}): {preview}"),
                None,
            ));
        }

        serde_json::from_slice(&buf).map_err(|e| {
            AppError::upstream(
                format!("{provider_label} geçerli JSON döndürmedi: {e}"),
                None,
            )
        })
    }

    pub async fn inspect(
        &self,
        target: &ParsedTarget,
        include_comments: bool,
        db: &Database,
        cipher: &Cipher,
    ) -> AppResult<ProfileReport> {
        let cfg = db
            .get_platform_runtime_config(target.platform, &self.config.env_defaults, cipher)
            .await?;

        let mut report = match cfg.mode {
            ProviderMode::Demo => demo::generate_report(target, include_comments),
            ProviderMode::Official => match target.platform {
                Platform::Youtube => {
                    youtube::inspect_official(self, target, &cfg, include_comments).await?
                }
                Platform::Instagram => {
                    instagram::inspect_official(self, target, &cfg, include_comments, db, cipher)
                        .await?
                }
                Platform::Tiktok => {
                    tiktok::inspect_official(self, target, db, cipher).await?
                }
            },
            ProviderMode::ScrapeCreators => match target.platform {
                Platform::Youtube => {
                    youtube::inspect_scrapecreators(self, target, &cfg, include_comments).await?
                }
                Platform::Instagram => {
                    instagram::inspect_scrapecreators(self, target, &cfg, include_comments).await?
                }
                Platform::Tiktok => {
                    tiktok::inspect_scrapecreators(self, target, &cfg, include_comments).await?
                }
            },
            ProviderMode::RapidApi => {
                inspect_rapidapi_generic(self, target, &cfg, include_comments).await?
            }
            ProviderMode::Apify => {
                inspect_apify_generic(self, target, &cfg, include_comments).await?
            }
            ProviderMode::Custom => {
                inspect_custom_generic(self, target, &cfg, include_comments).await?
            }
        };

        report.analytics = compute_analytics(&report.profile, &report.contents, &report.comments);
        Ok(report)
    }

    pub async fn build_oauth_authorize_url(
        &self,
        platform: Platform,
        state: &str,
        code_challenge: &str,
        db: &Database,
        cipher: &Cipher,
    ) -> AppResult<String> {
        let cfg = db
            .get_platform_runtime_config(platform, &self.config.env_defaults, cipher)
            .await?;
        let redirect_uri = format!(
            "{}/oauth/{}/callback",
            self.config.public_base_url,
            platform.as_str()
        );

        match platform {
            Platform::Youtube => youtube::authorize_url(&cfg, &redirect_uri, state, code_challenge),
            Platform::Instagram => instagram::authorize_url(&cfg, &redirect_uri, state),
            Platform::Tiktok => tiktok::authorize_url(&cfg, &redirect_uri, state, code_challenge),
        }
    }

    pub async fn exchange_oauth_code(
        &self,
        platform: Platform,
        code: &str,
        code_verifier: &str,
        db: &Database,
        cipher: &Cipher,
    ) -> AppResult<OAuthAccountView> {
        let cfg = db
            .get_platform_runtime_config(platform, &self.config.env_defaults, cipher)
            .await?;
        let redirect_uri = format!(
            "{}/oauth/{}/callback",
            self.config.public_base_url,
            platform.as_str()
        );

        match platform {
            Platform::Youtube => {
                youtube::exchange_code(self, &cfg, &redirect_uri, code, code_verifier, db, cipher)
                    .await
            }
            Platform::Instagram => {
                instagram::exchange_code(self, &cfg, &redirect_uri, code, db, cipher).await
            }
            Platform::Tiktok => {
                tiktok::exchange_code(self, &cfg, &redirect_uri, code, code_verifier, db, cipher)
                    .await
            }
        }
    }

    pub async fn fetch_private_insights(
        &self,
        account: &OAuthAccountSecret,
        days: u32,
        db: &Database,
        cipher: &Cipher,
    ) -> AppResult<PrivateInsightsReport> {
        if account.view.is_demo {
            return Ok(demo::generate_private_insights(&account.view, days));
        }
        let cfg = db
            .get_platform_runtime_config(account.view.platform, &self.config.env_defaults, cipher)
            .await?;

        match account.view.platform {
            Platform::Youtube => {
                youtube::fetch_private_insights(self, account, &cfg, days, db, cipher).await
            }
            Platform::Instagram => {
                instagram::fetch_private_insights(self, account, days).await
            }
            Platform::Tiktok => {
                tiktok::fetch_private_insights(self, account, &cfg, days, db, cipher).await
            }
        }
    }
}

pub fn make_cache_key(target: &ParsedTarget) -> String {
    let kind = match target.kind {
        crate::models::TargetKind::Profile => "profile",
        crate::models::TargetKind::Content => "content",
    };
    format!(
        "{}:{}:{}",
        target.platform.as_str(),
        kind,
        target.target_id.to_ascii_lowercase()
    )
}

async fn inspect_rapidapi_generic(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let api_key = cfg.third_party_api_key.as_deref().ok_or_else(|| {
        AppError::provider_config(
            format!("{} RapidAPI anahtarı tanımlı değil.", target.platform.display_name()),
            Some("Ayarlar sayfasından RapidAPI Key ve Host bilgilerini girin.".to_string()),
        )
    })?;
    let host = cfg.rapidapi_host.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "RapidAPI Host bilgisi eksik.",
            Some("Örneğin: instagram-scraper-api2.p.rapidapi.com".to_string()),
        )
    })?;

    let handle_or_id = target.handle.as_deref().unwrap_or(&target.target_id);
    let path = cfg
        .rapidapi_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|p| p.replace("{target}", handle_or_id))
        .unwrap_or_else(|| match target.platform {
            Platform::Youtube => format!("/channels?part=snippet,statistics&forHandle={handle_or_id}"),
            Platform::Instagram => format!("/v1/info?username_or_id_or_url={handle_or_id}"),
            Platform::Tiktok => format!("/user/info?unique_id={handle_or_id}"),
        });

    let normalized_path = if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    };
    let url = format!("https://{host}{normalized_path}");
    let req = hub
        .client
        .get(&url)
        .header("x-rapidapi-key", api_key)
        .header("x-rapidapi-host", host);

    let json = hub.fetch_json_bounded(req, "RapidAPI").await?;
    Ok(normalize_third_party_json(
        target,
        &json,
        &format!("rapidapi:{host}"),
        include_comments,
    ))
}

async fn inspect_apify_generic(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let token = cfg.third_party_api_key.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "Apify API Token tanımlı değil.",
            Some("Ayarlar sayfasından Apify tokenınızı ekleyin.".to_string()),
        )
    })?;
    let actor = cfg.apify_actor_id.as_deref().unwrap_or(match target.platform {
        Platform::Youtube => "streamers~youtube-scraper",
        Platform::Instagram => "apify~instagram-profile-scraper",
        Platform::Tiktok => "clockworks~tiktok-profile-scraper",
    });

    let handle_or_id = target.handle.as_deref().unwrap_or(&target.target_id);
    let payload = match target.platform {
        Platform::Youtube => serde_json::json!({
            "startUrls": [{"url": target.original_url}],
            "maxResults": 12
        }),
        Platform::Instagram => serde_json::json!({
            "usernames": [handle_or_id],
            "resultsLimit": 12
        }),
        Platform::Tiktok => serde_json::json!({
            "profiles": [handle_or_id],
            "resultsPerPage": 12
        }),
    };

    let url = format!("https://api.apify.com/v2/acts/{actor}/run-sync-get-dataset-items");
    let req = hub
        .client
        .post(&url)
        .query(&[("token", token), ("clean", "true")])
        .json(&payload);

    let json = hub.fetch_json_bounded(req, "Apify").await?;
    Ok(normalize_third_party_json(
        target,
        &json,
        &format!("apify:{actor}"),
        include_comments,
    ))
}

async fn inspect_custom_generic(
    hub: &ProviderHub,
    target: &ParsedTarget,
    cfg: &PlatformRuntimeConfig,
    include_comments: bool,
) -> AppResult<ProfileReport> {
    let tmpl = cfg.custom_endpoint_template.as_deref().ok_or_else(|| {
        AppError::provider_config(
            "Özel API şablon URL'si tanımlı değil.",
            Some("Ayarlar > Özel Şablon alanına https://.../?target={target} formatında URL girin.".to_string()),
        )
    })?;
    let handle_or_id = target.handle.as_deref().unwrap_or(&target.target_id);
    let encoded_target = url::form_urlencoded::byte_serialize(handle_or_id.as_bytes()).collect::<String>();
    let encoded_url = url::form_urlencoded::byte_serialize(target.original_url.as_bytes()).collect::<String>();
    let url = tmpl
        .replace("{target}", &encoded_target)
        .replace("{url}", &encoded_url);

    let mut req = hub.client.get(&url);
    if let Some(key) = cfg.third_party_api_key.as_deref() {
        req = req.header("x-api-key", key).bearer_auth(key);
    }
    let json = hub.fetch_json_bounded(req, "Özel API").await?;
    Ok(normalize_third_party_json(
        target,
        &json,
        "custom_endpoint",
        include_comments,
    ))
}

/// Resilient normalizer for heterogeneous RapidAPI / Apify / Custom JSON schemas
pub fn normalize_third_party_json(
    target: &ParsedTarget,
    raw: &Value,
    provider_used: &str,
    include_comments: bool,
) -> ProfileReport {
    let root = if let Some(arr) = raw.as_array() {
        arr.first().unwrap_or(raw)
    } else {
        raw
    };

    let user_obj = root
        .pointer("/data/user")
        .or_else(|| root.pointer("/data/userInfo/user"))
        .or_else(|| root.pointer("/userInfo/user"))
        .or_else(|| root.pointer("/graphql/user"))
        .or_else(|| root.get("user"))
        .or_else(|| root.get("channel"))
        .or_else(|| root.get("data"))
        .unwrap_or(root);

    let stats_obj = root
        .pointer("/data/userInfo/stats")
        .or_else(|| root.pointer("/userInfo/stats"))
        .or_else(|| user_obj.get("statistics"))
        .or_else(|| user_obj.get("stats"))
        .unwrap_or(user_obj);

    let fallback_handle = target
        .handle
        .clone()
        .unwrap_or_else(|| target.target_id.clone());

    let handle = pick_str(
        user_obj,
        &["username", "uniqueId", "unique_id", "handle", "customUrl", "screen_name"],
    )
    .unwrap_or_else(|| fallback_handle.clone())
    .trim_start_matches('@')
    .to_string();

    let display_name = pick_str(
        user_obj,
        &["full_name", "nickname", "title", "display_name", "name", "authorName"],
    )
    .unwrap_or_else(|| handle.clone());

    let bio = pick_str(
        user_obj,
        &["biography", "signature", "description", "bio"],
    )
    .unwrap_or_default();

    let avatar_url = pick_str(
        user_obj,
        &[
            "profile_pic_url_hd",
            "profile_pic_url",
            "avatarLarger",
            "avatarMedium",
            "avatar_url",
            "avatar",
            "thumbnailUrl",
        ],
    );

    let followers = pick_u64(
        stats_obj,
        &[
            "followerCount",
            "followersCount",
            "follower_count",
            "subscriberCount",
            "followers",
        ],
    )
    .or_else(|| pick_u64(user_obj, &["follower_count", "followersCount", "followers"]))
    .or_else(|| pick_u64(user_obj.pointer("/edge_followed_by").unwrap_or(&Value::Null), &["count"]));

    let following = pick_u64(
        stats_obj,
        &["followingCount", "following_count", "following"],
    )
    .or_else(|| pick_u64(user_obj, &["following_count", "followingCount"]))
    .or_else(|| pick_u64(user_obj.pointer("/edge_follow").unwrap_or(&Value::Null), &["count"]));

    let total_views = pick_u64(
        stats_obj,
        &["viewCount", "heartCount", "heart", "total_views", "playCount"],
    );

    let total_posts = pick_u64(
        stats_obj,
        &["videoCount", "mediaCount", "media_count", "postsCount", "total_posts"],
    )
    .or_else(|| pick_u64(user_obj, &["media_count", "postsCount"]));

    let verified = pick_bool(user_obj, &["is_verified", "verified", "isVerified"]).unwrap_or(false);

    let profile = ProfileMetrics {
        id: pick_str(user_obj, &["id", "pk", "uid", "channelId"])
            .unwrap_or_else(|| target.target_id.clone()),
        handle: handle.clone(),
        display_name,
        bio,
        avatar_url,
        profile_url: target.original_url.clone(),
        verified,
        followers,
        following,
        total_views,
        total_posts,
        country: pick_str(user_obj, &["country", "region"]),
        category: pick_str(user_obj, &["category_name", "category"]),
    };

    let raw_items: Vec<&Value> = if let Some(arr) = raw.as_array() {
        arr.iter().take(20).collect()
    } else if let Some(arr) = root
        .pointer("/data/items")
        .or_else(|| root.pointer("/data/videos"))
        .or_else(|| root.pointer("/data/aweme_list"))
        .or_else(|| root.get("items"))
        .or_else(|| root.get("videos"))
        .or_else(|| root.get("latestPosts"))
        .or_else(|| user_obj.pointer("/edge_owner_to_timeline_media/edges"))
        .and_then(|v| v.as_array())
    {
        arr.iter().take(20).collect()
    } else {
        vec![]
    };

    let mut contents = Vec::new();
    for (idx, item) in raw_items.iter().enumerate() {
        let node = item.get("node").unwrap_or(item);
        let item_stats = node.get("stats").or_else(|| node.get("statistics")).unwrap_or(node);
        let id = pick_str(node, &["id", "pk", "aweme_id", "videoId", "shortcode", "code"])
            .unwrap_or_else(|| format!("item_{idx}"));
        let caption = pick_str(node, &["desc", "caption", "title", "description"])
            .or_else(|| {
                node.pointer("/edge_media_to_caption/edges/0/node/text")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let title = pick_str(node, &["title"]).unwrap_or_else(|| {
            let line = caption.lines().next().unwrap_or(&caption);
            line.chars().take(72).collect()
        });
        let views = pick_u64(
            item_stats,
            &["playCount", "play_count", "video_view_count", "viewCount", "views"],
        );
        let likes = pick_u64(
            item_stats,
            &["diggCount", "digg_count", "like_count", "likeCount", "likes"],
        )
        .or_else(|| pick_u64(node.pointer("/edge_liked_by").unwrap_or(&Value::Null), &["count"]));
        let comments = pick_u64(
            item_stats,
            &["commentCount", "comment_count", "commentsCount", "comments"],
        )
        .or_else(|| {
            pick_u64(
                node.pointer("/edge_media_to_comment").unwrap_or(&Value::Null),
                &["count"],
            )
        });
        let shares = pick_u64(item_stats, &["shareCount", "share_count", "shares"]);
        let saves = pick_u64(item_stats, &["collectCount", "saveCount", "saves"]);
        let duration_sec = pick_u64(node, &["duration", "videoDuration"]);
        let hashtags = extract_hashtags(&format!("{title} {caption}"));
        let er = compute_content_er(views, likes, comments, shares, followers);

        let url = pick_str(node, &["url", "share_url", "videoUrl", "permalink"]).unwrap_or_else(
            || match target.platform {
                Platform::Youtube => format!("https://www.youtube.com/watch?v={id}"),
                Platform::Instagram => format!("https://www.instagram.com/p/{id}/"),
                Platform::Tiktok => format!("https://www.tiktok.com/@{handle}/video/{id}"),
            },
        );

        let published_at = pick_timestamp_iso(node, &["createTime", "create_time", "taken_at", "publishedAt", "timestamp"]);

        contents.push(ContentItem {
            id,
            content_type: match target.platform {
                Platform::Youtube => {
                    if duration_sec.map(|d| d <= 61).unwrap_or(false) {
                        "short".to_string()
                    } else {
                        "video".to_string()
                    }
                }
                Platform::Instagram => pick_str(node, &["media_type", "type"])
                    .unwrap_or_else(|| "reel".to_string()),
                Platform::Tiktok => "tiktok".to_string(),
            },
            title: if title.is_empty() {
                format!("Gönderi #{}", idx + 1)
            } else {
                title
            },
            caption,
            url,
            thumbnail_url: pick_str(
                node,
                &["cover", "thumbnail_url", "display_url", "thumbnailUrl", "originCover"],
            ),
            published_at,
            duration_sec,
            views,
            likes,
            comments,
            shares,
            saves,
            hashtags,
            engagement_rate_pct: er,
        });
    }

    let mut comments = Vec::new();
    if include_comments {
        if let Some(arr) = root.get("comments").and_then(|v| v.as_array()) {
            for (idx, c) in arr.iter().take(25).enumerate() {
                let text = pick_str(c, &["text", "comment", "body"]).unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                let sentiment = score_comment_sentiment(&text).to_string();
                comments.push(CommentItem {
                    id: pick_str(c, &["id", "cid"]).unwrap_or_else(|| format!("c_{idx}")),
                    author: pick_str(c, &["author", "username", "user"]).unwrap_or_else(|| "kullanici".into()),
                    text,
                    likes: pick_u64(c, &["likes", "digg_count", "like_count"]).unwrap_or(0),
                    published_at: pick_timestamp_iso(c, &["created_at", "create_time", "publishedAt"]),
                    sentiment,
                });
            }
        }
    }

    ProfileReport {
        cache_key: make_cache_key(target),
        platform: target.platform,
        provider_used: provider_used.to_string(),
        is_demo: false,
        cached: false,
        fetched_at: Utc::now().to_rfc3339(),
        target: target.clone(),
        profile,
        analytics: Default::default(),
        contents,
        comments,
    }
}

pub fn pick_str(obj: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = obj.get(*k) {
            if let Some(s) = val.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            } else if let Some(n) = val.as_i64() {
                return Some(n.to_string());
            } else if let Some(u) = val.as_u64() {
                return Some(u.to_string());
            }
        }
    }
    None
}

pub fn pick_u64(obj: &Value, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(val) = obj.get(*k) {
            if let Some(u) = val.as_u64() {
                return Some(u);
            }
            if let Some(i) = val.as_i64() {
                if i >= 0 {
                    return Some(i as u64);
                }
            }
            if let Some(s) = val.as_str() {
                if let Ok(u) = s.trim().replace(',', "").parse::<u64>() {
                    return Some(u);
                }
            }
        }
    }
    None
}

pub fn pick_bool(obj: &Value, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(val) = obj.get(*k) {
            if let Some(b) = val.as_bool() {
                return Some(b);
            }
        }
    }
    None
}

pub fn pick_timestamp_iso(obj: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = obj.get(*k) {
            if let Some(ts) = val.as_i64() {
                let secs = if ts > 1_000_000_000_000 { ts / 1000 } else { ts };
                if let Some(dt) = DateTime::from_timestamp(secs, 0) {
                    return Some(dt.to_rfc3339());
                }
            }
            if let Some(s) = val.as_str() {
                if DateTime::parse_from_rfc3339(s).is_ok() {
                    return Some(s.to_string());
                }
                if let Ok(ts) = s.parse::<i64>() {
                    let secs = if ts > 1_000_000_000_000 { ts / 1000 } else { ts };
                    if let Some(dt) = DateTime::from_timestamp(secs, 0) {
                        return Some(dt.to_rfc3339());
                    }
                }
            }
        }
    }
    None
}
