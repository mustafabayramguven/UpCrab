use crate::error::{AppError, AppResult};
use crate::models::{Platform, ProfileReport};
use crate::parser::parse_target;
use crate::providers::make_cache_key;
use crate::routes::AppState;
use axum::extract::{Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct ReportExportQuery {
    pub cache_key: Option<String>,
    pub query: Option<String>,
    pub platform: Option<Platform>,
}

pub async fn export_report(
    State(state): State<AppState>,
    Path(format): Path<String>,
    Query(params): Query<ReportExportQuery>,
) -> AppResult<Response> {
    let report = resolve_report(&state, params).await?;
    let safe_name = report
        .profile
        .handle
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect::<String>();
    let base_name = if safe_name.is_empty() {
        "rapor".to_string()
    } else {
        safe_name
    };

    match format.to_ascii_lowercase().as_str() {
        "json" => {
            let body = serde_json::to_string_pretty(&report)
                .map_err(|e| AppError::internal(e.to_string()))?;
            build_download_response(
                body.into_bytes(),
                "application/json; charset=utf-8",
                &format!("sosyalpulse-{}-{base_name}.json", report.platform.as_str()),
            )
        }
        "csv" => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "platform",
                "profile_handle",
                "profile_followers",
                "content_id",
                "content_type",
                "title",
                "published_at",
                "duration_sec",
                "views",
                "likes",
                "comments",
                "shares",
                "saves",
                "engagement_rate_pct",
                "url",
            ])
            .map_err(|e| AppError::internal(e.to_string()))?;

            if report.contents.is_empty() {
                wtr.write_record([
                    report.platform.as_str(),
                    &report.profile.handle,
                    &report.profile.followers.map(|v| v.to_string()).unwrap_or_default(),
                    "",
                    "profile",
                    &report.profile.display_name,
                    &report.fetched_at,
                    "",
                    &report.profile.total_views.map(|v| v.to_string()).unwrap_or_default(),
                    "",
                    "",
                    "",
                    "",
                    &format!("{:.2}", report.analytics.engagement_rate_pct),
                    &report.profile.profile_url,
                ])
                .map_err(|e| AppError::internal(e.to_string()))?;
            } else {
                for item in &report.contents {
                    wtr.write_record([
                        report.platform.as_str(),
                        &report.profile.handle,
                        &report.profile.followers.map(|v| v.to_string()).unwrap_or_default(),
                        &item.id,
                        &item.content_type,
                        &item.title,
                        item.published_at.as_deref().unwrap_or(""),
                        &item.duration_sec.map(|v| v.to_string()).unwrap_or_default(),
                        &item.views.map(|v| v.to_string()).unwrap_or_default(),
                        &item.likes.map(|v| v.to_string()).unwrap_or_default(),
                        &item.comments.map(|v| v.to_string()).unwrap_or_default(),
                        &item.shares.map(|v| v.to_string()).unwrap_or_default(),
                        &item.saves.map(|v| v.to_string()).unwrap_or_default(),
                        &item
                            .engagement_rate_pct
                            .map(|v| format!("{v:.2}"))
                            .unwrap_or_default(),
                        &item.url,
                    ])
                    .map_err(|e| AppError::internal(e.to_string()))?;
                }
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::internal(e.to_string()))?;
            build_download_response(
                bytes,
                "text/csv; charset=utf-8",
                &format!("sosyalpulse-{}-{base_name}.csv", report.platform.as_str()),
            )
        }
        _ => Err(AppError::bad_request(
            "Desteklenmeyen dışa aktarım biçimi. 'csv' veya 'json' kullanın.",
            None,
        )),
    }
}

pub async fn export_watchlist(
    State(state): State<AppState>,
    Path(format): Path<String>,
) -> AppResult<Response> {
    let items = state.db.list_watchlist().await?;
    match format.to_ascii_lowercase().as_str() {
        "json" => {
            let body = serde_json::to_string_pretty(&items)
                .map_err(|e| AppError::internal(e.to_string()))?;
            build_download_response(
                body.into_bytes(),
                "application/json; charset=utf-8",
                "sosyalpulse-watchlist.json",
            )
        }
        "csv" => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "id",
                "platform",
                "handle",
                "display_name",
                "interval_minutes",
                "last_checked_at",
                "followers",
                "delta_followers",
                "delta_followers_pct",
                "total_views",
                "avg_views",
                "engagement_rate_pct",
                "snapshot_count",
                "provider_used",
            ])
            .map_err(|e| AppError::internal(e.to_string()))?;

            for entry in &items {
                let latest = entry.latest.as_ref();
                wtr.write_record([
                    entry.item.id.as_str(),
                    entry.item.platform.as_str(),
                    entry.item.normalized_handle.as_str(),
                    entry.item.display_name.as_str(),
                    &entry.item.interval_minutes.to_string(),
                    entry.item.last_checked_at.as_deref().unwrap_or(""),
                    &latest
                        .and_then(|s| s.followers)
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    &entry
                        .delta_followers
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    &entry
                        .delta_followers_pct
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_default(),
                    &latest
                        .and_then(|s| s.total_views)
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    &latest
                        .and_then(|s| s.avg_views)
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    &latest
                        .and_then(|s| s.engagement_rate_pct)
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_default(),
                    &entry.snapshot_count.to_string(),
                    latest.map(|s| s.provider_used.as_str()).unwrap_or(""),
                ])
                .map_err(|e| AppError::internal(e.to_string()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::internal(e.to_string()))?;
            build_download_response(bytes, "text/csv; charset=utf-8", "sosyalpulse-watchlist.csv")
        }
        _ => Err(AppError::bad_request(
            "Desteklenmeyen biçim. 'csv' veya 'json' kullanın.",
            None,
        )),
    }
}

pub async fn export_watchlist_snapshots(
    State(state): State<AppState>,
    Path((id, format)): Path<(String, String)>,
) -> AppResult<Response> {
    let item = state
        .db
        .get_watchlist_item(&id)
        .await?
        .ok_or_else(|| AppError::not_found("Takip kaydı bulunamadı."))?;
    let snaps = state.db.list_watchlist_snapshots(&id, 500).await?;

    match format.to_ascii_lowercase().as_str() {
        "json" => {
            let body = serde_json::to_string_pretty(&serde_json::json!({
                "item": item,
                "snapshots": snaps
            }))
            .map_err(|e| AppError::internal(e.to_string()))?;
            build_download_response(
                body.into_bytes(),
                "application/json; charset=utf-8",
                &format!("sosyalpulse-snapshots-{}.json", item.normalized_handle),
            )
        }
        "csv" => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "snapshot_id",
                "captured_at",
                "platform",
                "handle",
                "provider_used",
                "is_demo",
                "followers",
                "following",
                "total_views",
                "total_posts",
                "avg_views",
                "engagement_rate_pct",
            ])
            .map_err(|e| AppError::internal(e.to_string()))?;

            for s in &snaps {
                wtr.write_record([
                    s.id.as_str(),
                    s.captured_at.as_str(),
                    item.platform.as_str(),
                    item.normalized_handle.as_str(),
                    s.provider_used.as_str(),
                    if s.is_demo { "true" } else { "false" },
                    &s.followers.map(|v| v.to_string()).unwrap_or_default(),
                    &s.following.map(|v| v.to_string()).unwrap_or_default(),
                    &s.total_views.map(|v| v.to_string()).unwrap_or_default(),
                    &s.total_posts.map(|v| v.to_string()).unwrap_or_default(),
                    &s.avg_views.map(|v| v.to_string()).unwrap_or_default(),
                    &s.engagement_rate_pct
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_default(),
                ])
                .map_err(|e| AppError::internal(e.to_string()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::internal(e.to_string()))?;
            build_download_response(
                bytes,
                "text/csv; charset=utf-8",
                &format!("sosyalpulse-snapshots-{}.csv", item.normalized_handle),
            )
        }
        _ => Err(AppError::bad_request(
            "Desteklenmeyen biçim. 'csv' veya 'json' kullanın.",
            None,
        )),
    }
}

async fn resolve_report(state: &AppState, params: ReportExportQuery) -> AppResult<ProfileReport> {
    if let Some(key) = params.cache_key.as_deref().filter(|s| !s.is_empty()) {
        if let Some(rep) = state.db.get_report_by_key_even_stale(key).await? {
            return Ok(rep);
        }
    }
    if let Some(query) = params.query.as_deref().filter(|s| !s.trim().is_empty()) {
        let target = parse_target(query, params.platform)?;
        let key = make_cache_key(&target);
        if let Some(rep) = state.db.get_report_by_key_even_stale(&key).await? {
            return Ok(rep);
        }
        return state
            .providers
            .inspect(&target, true, &state.db, &state.cipher)
            .await;
    }
    Err(AppError::bad_request(
        "Rapor dışa aktarımı için cache_key veya query parametresi gerekli.",
        None,
    ))
}

fn build_download_response(
    bytes: Vec<u8>,
    content_type: &str,
    filename: &str,
) -> AppResult<Response> {
    let mut resp = (StatusCode::OK, bytes).into_response();
    let ct = HeaderValue::from_str(content_type)
        .map_err(|e| AppError::internal(e.to_string()))?;
    let disp = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(|e| AppError::internal(e.to_string()))?;
    resp.headers_mut().insert(CONTENT_TYPE, ct);
    resp.headers_mut().insert(CONTENT_DISPOSITION, disp);
    Ok(resp)
}
