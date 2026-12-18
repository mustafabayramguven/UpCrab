use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Youtube,
    Instagram,
    Tiktok,
}

impl Platform {
    pub fn as_str(&self) -> &'static str {
        match self {
            Platform::Youtube => "youtube",
            Platform::Instagram => "instagram",
            Platform::Tiktok => "tiktok",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Platform::Youtube => "YouTube",
            Platform::Instagram => "Instagram",
            Platform::Tiktok => "TikTok",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Platform {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "youtube" | "yt" => Ok(Platform::Youtube),
            "instagram" | "ig" => Ok(Platform::Instagram),
            "tiktok" | "tt" => Ok(Platform::Tiktok),
            other => Err(format!("Bilinmeyen platform: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ProviderMode {
    #[default]
    #[serde(rename = "demo")]
    Demo,
    #[serde(rename = "official")]
    Official,
    #[serde(rename = "scrapecreators")]
    ScrapeCreators,
    #[serde(rename = "rapidapi")]
    RapidApi,
    #[serde(rename = "apify")]
    Apify,
    #[serde(rename = "custom")]
    Custom,
}

impl ProviderMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderMode::Demo => "demo",
            ProviderMode::Official => "official",
            ProviderMode::ScrapeCreators => "scrapecreators",
            ProviderMode::RapidApi => "rapidapi",
            ProviderMode::Apify => "apify",
            ProviderMode::Custom => "custom",
        }
    }
}

impl FromStr for ProviderMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "demo" => Ok(ProviderMode::Demo),
            "official" => Ok(ProviderMode::Official),
            "scrapecreators" => Ok(ProviderMode::ScrapeCreators),
            "rapidapi" => Ok(ProviderMode::RapidApi),
            "apify" => Ok(ProviderMode::Apify),
            "custom" => Ok(ProviderMode::Custom),
            other => Err(format!("Bilinmeyen sağlayıcı modu: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Profile,
    Content,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedTarget {
    pub platform: Platform,
    pub kind: TargetKind,
    pub handle: Option<String>,
    pub target_id: String,
    pub original_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileMetrics {
    pub id: String,
    pub handle: String,
    pub display_name: String,
    pub bio: String,
    pub avatar_url: Option<String>,
    pub profile_url: String,
    pub verified: bool,
    pub followers: Option<u64>,
    pub following: Option<u64>,
    pub total_views: Option<u64>,
    pub total_posts: Option<u64>,
    pub country: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentItem {
    pub id: String,
    pub content_type: String,
    pub title: String,
    pub caption: String,
    pub url: String,
    pub thumbnail_url: Option<String>,
    pub published_at: Option<String>,
    pub duration_sec: Option<u64>,
    pub views: Option<u64>,
    pub likes: Option<u64>,
    pub comments: Option<u64>,
    pub shares: Option<u64>,
    pub saves: Option<u64>,
    pub hashtags: Vec<String>,
    pub engagement_rate_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentItem {
    pub id: String,
    pub author: String,
    pub text: String,
    pub likes: u64,
    pub published_at: Option<String>,
    pub sentiment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TagStat {
    pub tag: String,
    pub count: u32,
    pub avg_views: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DayBucket {
    pub day: String,
    pub posts: u32,
    pub avg_views: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SentimentBreakdown {
    pub positive: u32,
    pub neutral: u32,
    pub negative: u32,
    pub top_keywords: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DerivedAnalytics {
    pub sampled_posts: u32,
    pub engagement_rate_pct: f64,
    pub avg_views: u64,
    pub median_views: u64,
    pub avg_likes: u64,
    pub avg_comments: u64,
    pub avg_shares: u64,
    pub like_to_view_pct: f64,
    pub comment_to_view_pct: f64,
    pub posts_per_week: f64,
    pub viral_outliers: u32,
    pub top_hashtags: Vec<TagStat>,
    pub publish_days: Vec<DayBucket>,
    pub comment_sentiment: SentimentBreakdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileReport {
    pub cache_key: String,
    pub platform: Platform,
    pub provider_used: String,
    pub is_demo: bool,
    pub cached: bool,
    pub fetched_at: String,
    pub target: ParsedTarget,
    pub profile: ProfileMetrics,
    pub analytics: DerivedAnalytics,
    pub contents: Vec<ContentItem>,
    pub comments: Vec<CommentItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryItem {
    pub cache_key: String,
    pub platform: Platform,
    pub target_display: String,
    pub provider_used: String,
    pub is_demo: bool,
    pub followers: Option<u64>,
    pub engagement_rate_pct: f64,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistItem {
    pub id: String,
    pub platform: Platform,
    pub target_input: String,
    pub normalized_handle: String,
    pub display_name: String,
    pub interval_minutes: u32,
    pub last_checked_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistSnapshot {
    pub id: String,
    pub watchlist_id: String,
    pub captured_at: String,
    pub provider_used: String,
    pub is_demo: bool,
    pub followers: Option<u64>,
    pub following: Option<u64>,
    pub total_views: Option<u64>,
    pub total_posts: Option<u64>,
    pub avg_views: Option<u64>,
    pub engagement_rate_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistItemWithLatest {
    #[serde(flatten)]
    pub item: WatchlistItem,
    pub latest: Option<WatchlistSnapshot>,
    pub delta_followers: Option<i64>,
    pub delta_followers_pct: Option<f64>,
    pub delta_views: Option<i64>,
    pub delta_er: Option<f64>,
    pub snapshot_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthAccountView {
    pub id: String,
    pub platform: Platform,
    pub external_account_id: String,
    pub handle: String,
    pub display_name: String,
    pub scopes: String,
    pub is_demo: bool,
    pub expires_at: Option<String>,
    pub connected_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct OAuthAccountSecret {
    pub view: OAuthAccountView,
    pub access_token: String,
    pub refresh_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivateSummary {
    pub reach: u64,
    pub impressions: u64,
    pub watch_time_minutes: u64,
    pub profile_views: u64,
    pub saves: u64,
    pub net_followers: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyInsightPoint {
    pub date: String,
    pub views: u64,
    pub reach: u64,
    pub engagements: u64,
    pub net_followers: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegionMetric {
    pub region: String,
    pub views: u64,
    pub share_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivateInsightsReport {
    pub account: OAuthAccountView,
    pub period_days: u32,
    pub provider_used: String,
    pub is_demo: bool,
    pub summary: PrivateSummary,
    pub daily: Vec<DailyInsightPoint>,
    pub top_regions: Vec<RegionMetric>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlatformRuntimeConfig {
    pub mode: ProviderMode,
    pub official_api_key: Option<String>,
    pub official_user_id: Option<String>,
    pub oauth_client_id: Option<String>,
    pub oauth_client_secret: Option<String>,
    pub third_party_api_key: Option<String>,
    pub rapidapi_host: Option<String>,
    pub rapidapi_path: Option<String>,
    pub apify_actor_id: Option<String>,
    pub custom_endpoint_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformSettingsView {
    pub mode: ProviderMode,
    pub official_api_key_masked: Option<String>,
    pub has_official_api_key: bool,
    pub official_user_id: Option<String>,
    pub oauth_client_id: Option<String>,
    pub oauth_client_secret_masked: Option<String>,
    pub has_oauth_client_secret: bool,
    pub third_party_api_key_masked: Option<String>,
    pub has_third_party_api_key: bool,
    pub rapidapi_host: Option<String>,
    pub rapidapi_path: Option<String>,
    pub apify_actor_id: Option<String>,
    pub custom_endpoint_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsPayload {
    pub scheduler_enabled: bool,
    pub default_interval_minutes: u32,
    pub cache_ttl_minutes: u64,
    pub youtube: PlatformSettingsView,
    pub instagram: PlatformSettingsView,
    pub tiktok: PlatformSettingsView,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlatformSettingsUpdate {
    pub mode: Option<ProviderMode>,
    pub official_api_key: Option<String>,
    pub clear_official_api_key: Option<bool>,
    pub official_user_id: Option<String>,
    pub oauth_client_id: Option<String>,
    pub oauth_client_secret: Option<String>,
    pub clear_oauth_client_secret: Option<bool>,
    pub third_party_api_key: Option<String>,
    pub clear_third_party_api_key: Option<bool>,
    pub rapidapi_host: Option<String>,
    pub rapidapi_path: Option<String>,
    pub apify_actor_id: Option<String>,
    pub custom_endpoint_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SettingsUpdatePayload {
    pub scheduler_enabled: Option<bool>,
    pub default_interval_minutes: Option<u32>,
    pub cache_ttl_minutes: Option<u64>,
    pub youtube: Option<PlatformSettingsUpdate>,
    pub instagram: Option<PlatformSettingsUpdate>,
    pub tiktok: Option<PlatformSettingsUpdate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemTelemetry {
    pub version: String,
    pub arch: String,
    pub uptime_seconds: u64,
    pub rss_mb: f64,
    pub peak_rss_mb: f64,
    pub ram_budget_mb: f64,
    pub db_size_kb: u64,
    pub wal_size_kb: u64,
    pub cache_entries: u64,
    pub watchlist_count: u64,
    pub oauth_accounts_count: u64,
    pub tokio_workers: usize,
    pub auth_enabled: bool,
}
