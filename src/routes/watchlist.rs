use crate::error::{AppError, AppResult};
use crate::models::{Platform, WatchlistItem, WatchlistItemWithLatest, WatchlistSnapshot};
use crate::parser::parse_target;
use crate::routes::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct CreateWatchlistRequest {
    pub query: String,
    pub platform: Option<Platform>,
    pub interval_minutes: Option<u32>,
}

#[derive(Deserialize)]
pub struct SnapshotsQuery {
    pub limit: Option<usize>,
}

#[derive(Serialize)]
pub struct DeleteResponse {
    pub deleted: bool,
}

#[derive(Serialize)]
pub struct RefreshAllResponse {
    pub refreshed: usize,
    pub failed: usize,
    pub items: Vec<WatchlistItemWithLatest>,
}

#[derive(Serialize)]
pub struct SnapshotsResponse {
    pub item: WatchlistItem,
    pub snapshots: Vec<WatchlistSnapshot>,
}

pub async fn list(State(state): State<AppState>) -> AppResult<Json<Vec<WatchlistItemWithLatest>>> {
    let items = state.db.list_watchlist().await?;
    Ok(Json(items))
}

pub async fn create(
    State(state): State<AppState>,
    Json(payload): Json<CreateWatchlistRequest>,
) -> AppResult<Json<WatchlistItemWithLatest>> {
    let target = parse_target(&payload.query, payload.platform)?;
    let report = state
        .providers
        .inspect(&target, false, &state.db, &state.cipher)
        .await?;

    let ttl = state
        .db
        .get_cache_ttl_minutes(state.config.cache_ttl_minutes)
        .await
        .unwrap_or(state.config.cache_ttl_minutes);
    state.db.put_cached_report(&report, ttl).await?;

    let normalized_handle = if !report.profile.handle.is_empty() {
        report.profile.handle.clone()
    } else {
        target.target_id.clone()
    };

    let settings = state
        .db
        .get_settings_payload(&state.config, &state.cipher)
        .await?;
    let interval = payload
        .interval_minutes
        .unwrap_or(settings.default_interval_minutes);

    let item = state
        .db
        .upsert_watchlist_item(
            target.platform,
            payload.query.trim().to_string(),
            normalized_handle,
            report.profile.display_name.clone(),
            interval,
        )
        .await?;

    state
        .db
        .record_watchlist_snapshot(&item.id, &report)
        .await?;

    let all = state.db.list_watchlist().await?;
    let found = all
        .into_iter()
        .find(|w| w.item.id == item.id)
        .ok_or_else(|| AppError::internal("Takip öğesi kaydedildi ancak listelenemedi"))?;
    Ok(Json(found))
}

pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<DeleteResponse>> {
    let deleted = state.db.delete_watchlist_item(&id).await?;
    if !deleted {
        return Err(AppError::not_found("Silinecek takip kaydı bulunamadı."));
    }
    Ok(Json(DeleteResponse { deleted }))
}

pub async fn refresh_one(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<WatchlistItemWithLatest>> {
    let item = state
        .db
        .get_watchlist_item(&id)
        .await?
        .ok_or_else(|| AppError::not_found("Takip kaydı bulunamadı."))?;

    let target = parse_target(&item.target_input, Some(item.platform))?;
    let report = state
        .providers
        .inspect(&target, false, &state.db, &state.cipher)
        .await?;

    let ttl = state
        .db
        .get_cache_ttl_minutes(state.config.cache_ttl_minutes)
        .await
        .unwrap_or(state.config.cache_ttl_minutes);
    state.db.put_cached_report(&report, ttl).await?;
    state
        .db
        .record_watchlist_snapshot(&item.id, &report)
        .await?;

    let all = state.db.list_watchlist().await?;
    let updated = all
        .into_iter()
        .find(|w| w.item.id == item.id)
        .ok_or_else(|| AppError::not_found("Güncellenmiş takip kaydı bulunamadı."))?;
    Ok(Json(updated))
}

pub async fn refresh_all(State(state): State<AppState>) -> AppResult<Json<RefreshAllResponse>> {
    let items = state.db.list_watchlist().await?;
    let mut refreshed = 0usize;
    let mut failed = 0usize;
    let ttl = state
        .db
        .get_cache_ttl_minutes(state.config.cache_ttl_minutes)
        .await
        .unwrap_or(state.config.cache_ttl_minutes);

    for entry in items {
        let Ok(target) = parse_target(&entry.item.target_input, Some(entry.item.platform)) else {
            failed += 1;
            continue;
        };
        match state
            .providers
            .inspect(&target, false, &state.db, &state.cipher)
            .await
        {
            Ok(report) => {
                let _ = state.db.put_cached_report(&report, ttl).await;
                if state
                    .db
                    .record_watchlist_snapshot(&entry.item.id, &report)
                    .await
                    .is_ok()
                {
                    refreshed += 1;
                } else {
                    failed += 1;
                }
            }
            Err(_) => {
                failed += 1;
            }
        }
    }

    let latest_items = state.db.list_watchlist().await?;
    Ok(Json(RefreshAllResponse {
        refreshed,
        failed,
        items: latest_items,
    }))
}

pub async fn snapshots(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SnapshotsQuery>,
) -> AppResult<Json<SnapshotsResponse>> {
    let item = state
        .db
        .get_watchlist_item(&id)
        .await?
        .ok_or_else(|| AppError::not_found("Takip kaydı bulunamadı."))?;
    let snapshots = state
        .db
        .list_watchlist_snapshots(&id, query.limit.unwrap_or(180))
        .await?;
    Ok(Json(SnapshotsResponse { item, snapshots }))
}
