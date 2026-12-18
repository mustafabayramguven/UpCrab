use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind_addr: String,
    pub database_path: PathBuf,
    pub public_base_url: String,
    pub app_admin_password: Option<String>,
    pub app_api_token: Option<String>,
    pub app_secret_key: Option<String>,
    pub tokio_worker_threads: usize,
    pub cache_ttl_minutes: u64,
    pub max_concurrent_upstream: usize,
    pub env_defaults: EnvProviderDefaults,
}

#[derive(Debug, Clone, Default)]
pub struct EnvProviderDefaults {
    pub youtube_api_key: Option<String>,
    pub youtube_oauth_client_id: Option<String>,
    pub youtube_oauth_client_secret: Option<String>,
    pub instagram_access_token: Option<String>,
    pub instagram_ig_user_id: Option<String>,
    pub instagram_app_id: Option<String>,
    pub instagram_app_secret: Option<String>,
    pub tiktok_client_key: Option<String>,
    pub tiktok_client_secret: Option<String>,
    pub scrapecreators_api_key: Option<String>,
    pub rapidapi_key: Option<String>,
    pub apify_api_token: Option<String>,
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl AppConfig {
    pub fn from_env() -> Self {
        let bind_addr =
            non_empty_env("BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let database_path = PathBuf::from(
            non_empty_env("DATABASE_PATH").unwrap_or_else(|| "./data/sosyalpulse.db".to_string()),
        );
        let public_base_url = non_empty_env("PUBLIC_BASE_URL")
            .unwrap_or_else(|| "http://localhost:8080".to_string())
            .trim_end_matches('/')
            .to_string();

        let tokio_worker_threads = non_empty_env("TOKIO_WORKER_THREADS")
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.clamp(1, 8))
            .unwrap_or(2);

        let cache_ttl_minutes = non_empty_env("CACHE_TTL_MINUTES")
            .and_then(|v| v.parse::<u64>().ok())
            .map(|n| n.clamp(1, 1440))
            .unwrap_or(15);

        let max_concurrent_upstream = non_empty_env("MAX_CONCURRENT_UPSTREAM")
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.clamp(1, 16))
            .unwrap_or(4);

        Self {
            bind_addr,
            database_path,
            public_base_url,
            app_admin_password: non_empty_env("APP_ADMIN_PASSWORD"),
            app_api_token: non_empty_env("APP_API_TOKEN"),
            app_secret_key: non_empty_env("APP_SECRET_KEY"),
            tokio_worker_threads,
            cache_ttl_minutes,
            max_concurrent_upstream,
            env_defaults: EnvProviderDefaults {
                youtube_api_key: non_empty_env("YOUTUBE_API_KEY"),
                youtube_oauth_client_id: non_empty_env("YOUTUBE_OAUTH_CLIENT_ID"),
                youtube_oauth_client_secret: non_empty_env("YOUTUBE_OAUTH_CLIENT_SECRET"),
                instagram_access_token: non_empty_env("INSTAGRAM_ACCESS_TOKEN"),
                instagram_ig_user_id: non_empty_env("INSTAGRAM_IG_USER_ID"),
                instagram_app_id: non_empty_env("INSTAGRAM_APP_ID"),
                instagram_app_secret: non_empty_env("INSTAGRAM_APP_SECRET"),
                tiktok_client_key: non_empty_env("TIKTOK_CLIENT_KEY"),
                tiktok_client_secret: non_empty_env("TIKTOK_CLIENT_SECRET"),
                scrapecreators_api_key: non_empty_env("SCRAPECREATORS_API_KEY"),
                rapidapi_key: non_empty_env("RAPIDAPI_KEY"),
                apify_api_token: non_empty_env("APIFY_API_TOKEN"),
            },
        }
    }

    pub fn auth_enabled(&self) -> bool {
        self.app_admin_password.is_some() || self.app_api_token.is_some()
    }

    pub fn effective_api_token(&self) -> Option<&str> {
        self.app_api_token
            .as_deref()
            .or(self.app_admin_password.as_deref())
    }
}
