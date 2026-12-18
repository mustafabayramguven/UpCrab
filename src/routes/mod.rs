pub mod auth;
pub mod export;
pub mod inspect;
pub mod oauth;
pub mod settings;
pub mod static_files;
pub mod watchlist;

use crate::auth::{require_auth, AuthContext};
use crate::config::AppConfig;
use crate::crypto::Cipher;
use crate::db::Database;
use crate::providers::ProviderHub;
use axum::middleware;
use axum::routing::{delete, get, post};
use axum::Router;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub db: Database,
    pub cipher: Cipher,
    pub providers: ProviderHub,
    pub auth: AuthContext,
    pub started_at: Instant,
}

pub fn build_router(state: AppState) -> Router {
    let auth_ctx = state.auth.clone();

    let api_routes = Router::new()
        .route("/health", get(inspect::health))
        .route("/auth/status", get(auth::status))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/inspect", post(inspect::inspect_post).get(inspect::inspect_get))
        .route("/history", get(inspect::history))
        .route("/system", get(inspect::system_telemetry))
        .route("/watchlist", get(watchlist::list).post(watchlist::create))
        .route("/watchlist/refresh-all", post(watchlist::refresh_all))
        .route("/watchlist/{id}", delete(watchlist::remove))
        .route("/watchlist/{id}/refresh", post(watchlist::refresh_one))
        .route("/watchlist/{id}/snapshots", get(watchlist::snapshots))
        .route("/oauth/accounts", get(oauth::list_accounts))
        .route("/oauth/accounts/{id}", delete(oauth::delete_account))
        .route("/oauth/accounts/{id}/insights", get(oauth::insights))
        .route("/oauth/{platform}/start", get(oauth::start))
        .route("/oauth/demo-connect/{platform}", post(oauth::demo_connect))
        .route("/export/report/{format}", get(export::export_report))
        .route("/export/watchlist/{format}", get(export::export_watchlist))
        .route(
            "/export/watchlist/{id}/snapshots/{format}",
            get(export::export_watchlist_snapshots),
        )
        .route("/settings", get(settings::get_settings).put(settings::update_settings))
        .layer(middleware::from_fn_with_state(auth_ctx, require_auth));

    Router::new()
        .nest("/api/v1", api_routes)
        .route("/oauth/{platform}/callback", get(oauth::callback))
        .route("/", get(static_files::index))
        .route("/{*path}", get(static_files::asset))
        .with_state(state)
}
