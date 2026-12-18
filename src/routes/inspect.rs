use crate::error::AppResult;
use crate::models::{HistoryItem, Platform, ProfileReport, SystemTelemetry};
use crate::parser::parse_target;
use crate::providers::make_cache_key;
use crate::routes::AppState;
use crate::system::collect_telemetry;
use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct InspectPayload {
    pub query: String,
    pub platform: Option<Platform>,
    #[serde(default)]
    pub force_refresh: bool,
    #[serde(default = "default_true")]
    pub include_comments: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub version: &'static str,
    pub uptime_seconds: u64,
}

pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        uptime_seconds: state.started_at.elapsed().as_secs(),
    })
}

pub async fn inspect_post(
    State(state): State<AppState>,
    Json(payload): Json<InspectPayload>,
) -> AppResult<Json<ProfileReport>> {
    run_inspect(&state, payload).await.map(Json)
}

pub async fn inspect_get(
    State(state): State<AppState>,
    Query(payload): Query<InspectPayload>,
) -> AppResult<Json<ProfileReport>> {
    run_inspect(&state, payload).await.map(Json)
}

async fn run_inspect(state: &AppState, payload: InspectPayload) -> AppResult<ProfileReport> {
    let target = parse_target(&payload.query, payload.platform)?;
    let cache_key = make_cache_key(&target);

    if !payload.force_refresh {
        if let Some(cached) = state.db.get_cached_report(&cache_key).await? {
            if !payload.include_comments || !cached.comments.is_empty() || !cached.is_demo {
                return Ok(cached);
            }
        }
    }

    let report = state
        .providers
        .inspect(&target, payload.include_comments, &state.db, &state.cipher)
        .await?;

    let ttl = state
        .db
        .get_cache_ttl_minutes(state.config.cache_ttl_minutes)
        .await
        .unwrap_or(state.config.cache_ttl_minutes);
    state.db.put_cached_report(&report, ttl).await?;

    Ok(report)
}

pub async fn history(State(state): State<AppState>) -> AppResult<Json<Vec<HistoryItem>>> {
    let items = state.db.list_history(15).await?;
    Ok(Json(items))
}

pub async fn system_telemetry(State(state): State<AppState>) -> AppResult<Json<SystemTelemetry>> {
    let tel = collect_telemetry(
        &state.db,
        state.started_at,
        state.config.tokio_worker_threads,
        state.config.auth_enabled(),
    )
    .await?;
    Ok(Json(tel))
}
