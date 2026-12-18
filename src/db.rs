use crate::config::{AppConfig, EnvProviderDefaults};
use crate::crypto::{is_masked_placeholder, mask_secret, Cipher};
use crate::error::{AppError, AppResult};
use crate::models::{
    HistoryItem, OAuthAccountSecret, OAuthAccountView, Platform, PlatformRuntimeConfig,
    PlatformSettingsUpdate, PlatformSettingsView, ProfileReport, ProviderMode, SettingsPayload,
    SettingsUpdatePayload, WatchlistItem, WatchlistItemWithLatest, WatchlistSnapshot,
};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
}

impl Database {
    pub fn open(db_path: &Path) -> AppResult<Self> {
        if db_path != Path::new(":memory:") {
            if let Some(parent) = db_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).map_err(|e| {
                        AppError::internal(format!("Veritabanı klasörü oluşturulamadı: {e}"))
                    })?;
                }
            }
        }

        let conn = Connection::open(db_path)
            .map_err(|e| AppError::internal(format!("SQLite açılamadı: {e}")))?;

        init_connection(&conn)?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: db_path.to_path_buf(),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub async fn run<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .map_err(|_| AppError::internal("SQLite kilit hatası"))?;
            f(&mut guard)
        })
        .await
        .map_err(|e| AppError::internal(format!("Veritabanı görevi başarısız: {e}")))?
    }

    pub async fn table_counts(&self) -> AppResult<(u64, u64, u64)> {
        self.run(|conn| {
            let cache_entries: u64 = conn
                .query_row("SELECT COUNT(*) FROM inspect_cache", [], |r| r.get(0))
                .unwrap_or(0);
            let watchlist_count: u64 = conn
                .query_row("SELECT COUNT(*) FROM watchlist_items", [], |r| r.get(0))
                .unwrap_or(0);
            let oauth_accounts_count: u64 = conn
                .query_row("SELECT COUNT(*) FROM oauth_accounts", [], |r| r.get(0))
                .unwrap_or(0);
            Ok((cache_entries, watchlist_count, oauth_accounts_count))
        })
        .await
    }

    pub async fn get_cached_report(&self, cache_key: &str) -> AppResult<Option<ProfileReport>> {
        let key = cache_key.to_string();
        let now_iso = Utc::now().to_rfc3339();
        self.run(move |conn| {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT report_json, expires_at FROM inspect_cache WHERE cache_key = ?1",
                    params![key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| AppError::internal(format!("Önbellek okuma hatası: {e}")))?;

            let Some((report_json, expires_at)) = row else {
                return Ok(None);
            };
            if expires_at <= now_iso {
                return Ok(None);
            }
            let mut report: ProfileReport = serde_json::from_str(&report_json)
                .map_err(|e| AppError::internal(format!("Önbellek JSON çözümleme hatası: {e}")))?;
            report.cached = true;
            Ok(Some(report))
        })
        .await
    }

    pub async fn get_report_by_key_even_stale(
        &self,
        cache_key: &str,
    ) -> AppResult<Option<ProfileReport>> {
        let key = cache_key.to_string();
        self.run(move |conn| {
            let row: Option<String> = conn
                .query_row(
                    "SELECT report_json FROM inspect_cache WHERE cache_key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| AppError::internal(format!("Önbellek okuma hatası: {e}")))?;
            match row {
                Some(json) => {
                    let report: ProfileReport = serde_json::from_str(&json).map_err(|e| {
                        AppError::internal(format!("Önbellek JSON çözümleme hatası: {e}"))
                    })?;
                    Ok(Some(report))
                }
                None => Ok(None),
            }
        })
        .await
    }

    pub async fn put_cached_report(
        &self,
        report: &ProfileReport,
        ttl_minutes: u64,
    ) -> AppResult<()> {
        let report_clone = report.clone();
        let json = serde_json::to_string(&report_clone)
            .map_err(|e| AppError::internal(format!("Rapor serileştirme hatası: {e}")))?;
        let expires_at = (Utc::now() + Duration::minutes(ttl_minutes as i64)).to_rfc3339();
        let target_display = if report.profile.handle.is_empty() {
            report.target.target_id.clone()
        } else {
            report.profile.handle.clone()
        };

        self.run(move |conn| {
            conn.execute(
                "INSERT INTO inspect_cache
                 (cache_key, platform, target_display, provider_used, is_demo, followers, engagement_rate_pct, report_json, fetched_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(cache_key) DO UPDATE SET
                    platform = excluded.platform,
                    target_display = excluded.target_display,
                    provider_used = excluded.provider_used,
                    is_demo = excluded.is_demo,
                    followers = excluded.followers,
                    engagement_rate_pct = excluded.engagement_rate_pct,
                    report_json = excluded.report_json,
                    fetched_at = excluded.fetched_at,
                    expires_at = excluded.expires_at",
                params![
                    report_clone.cache_key,
                    report_clone.platform.as_str(),
                    target_display,
                    report_clone.provider_used,
                    if report_clone.is_demo { 1 } else { 0 },
                    report_clone.profile.followers.map(|v| v as i64),
                    report_clone.analytics.engagement_rate_pct,
                    json,
                    report_clone.fetched_at,
                    expires_at
                ],
            )
            .map_err(|e| AppError::internal(format!("Önbellek yazma hatası: {e}")))?;

            // Keep bounded max 100 entries for 1 GB VPS disk/RAM discipline
            conn.execute(
                "DELETE FROM inspect_cache WHERE cache_key NOT IN (
                    SELECT cache_key FROM inspect_cache ORDER BY fetched_at DESC LIMIT 100
                )",
                [],
            )
            .map_err(|e| AppError::internal(format!("Önbellek temizleme hatası: {e}")))?;

            Ok(())
        })
        .await
    }

    pub async fn list_history(&self, limit: usize) -> AppResult<Vec<HistoryItem>> {
        let lim = limit.clamp(1, 50) as i64;
        self.run(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT cache_key, platform, target_display, provider_used, is_demo, followers, engagement_rate_pct, fetched_at
                     FROM inspect_cache
                     ORDER BY fetched_at DESC
                     LIMIT ?1",
                )
                .map_err(|e| AppError::internal(format!("Geçmiş sorgu hatası: {e}")))?;

            let rows = stmt
                .query_map(params![lim], |r| {
                    let plat_str: String = r.get(1)?;
                    let platform = Platform::from_str(&plat_str).unwrap_or(Platform::Youtube);
                    let followers: Option<i64> = r.get(5)?;
                    Ok(HistoryItem {
                        cache_key: r.get(0)?,
                        platform,
                        target_display: r.get(2)?,
                        provider_used: r.get(3)?,
                        is_demo: r.get::<_, i64>(4)? != 0,
                        followers: followers.and_then(|v| u64::try_from(v).ok()),
                        engagement_rate_pct: r.get(6)?,
                        fetched_at: r.get(7)?,
                    })
                })
                .map_err(|e| AppError::internal(format!("Geçmiş okuma hatası: {e}")))?;

            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| AppError::internal(e.to_string()))?);
            }
            Ok(out)
        })
        .await
    }

    pub async fn prune_expired_cache_and_states(&self) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        self.run(move |conn| {
            conn.execute(
                "DELETE FROM inspect_cache WHERE expires_at <= ?1",
                params![now],
            )
            .ok();
            conn.execute(
                "DELETE FROM oauth_states WHERE expires_at <= ?1",
                params![now],
            )
            .ok();
            Ok(())
        })
        .await
    }

    // ---------------- Watchlist ----------------

    pub async fn upsert_watchlist_item(
        &self,
        platform: Platform,
        target_input: String,
        normalized_handle: String,
        display_name: String,
        interval_minutes: u32,
    ) -> AppResult<WatchlistItem> {
        let now = Utc::now().to_rfc3339();
        let interval = interval_minutes.clamp(15, 10080);

        self.run(move |conn| {
            let existing: Option<WatchlistItem> = conn
                .query_row(
                    "SELECT id, platform, target_input, normalized_handle, display_name, interval_minutes, last_checked_at, created_at
                     FROM watchlist_items
                     WHERE platform = ?1 AND lower(normalized_handle) = lower(?2)",
                    params![platform.as_str(), normalized_handle],
                    map_watchlist_item,
                )
                .optional()
                .map_err(|e| AppError::internal(format!("Watchlist sorgu hatası: {e}")))?;

            if let Some(mut item) = existing {
                conn.execute(
                    "UPDATE watchlist_items
                     SET target_input = ?1, display_name = ?2, interval_minutes = ?3
                     WHERE id = ?4",
                    params![target_input, display_name, interval, item.id],
                )
                .map_err(|e| AppError::internal(format!("Watchlist güncelleme hatası: {e}")))?;
                item.target_input = target_input;
                item.display_name = display_name;
                item.interval_minutes = interval;
                return Ok(item);
            }

            let item = WatchlistItem {
                id: Uuid::new_v4().to_string(),
                platform,
                target_input,
                normalized_handle,
                display_name,
                interval_minutes: interval,
                last_checked_at: None,
                created_at: now,
            };

            conn.execute(
                "INSERT INTO watchlist_items
                 (id, platform, target_input, normalized_handle, display_name, interval_minutes, last_checked_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    item.id,
                    item.platform.as_str(),
                    item.target_input,
                    item.normalized_handle,
                    item.display_name,
                    item.interval_minutes,
                    item.last_checked_at,
                    item.created_at
                ],
            )
            .map_err(|e| AppError::internal(format!("Watchlist ekleme hatası: {e}")))?;

            Ok(item)
        })
        .await
    }

    pub async fn get_watchlist_item(&self, id: &str) -> AppResult<Option<WatchlistItem>> {
        let id = id.to_string();
        self.run(move |conn| {
            conn.query_row(
                "SELECT id, platform, target_input, normalized_handle, display_name, interval_minutes, last_checked_at, created_at
                 FROM watchlist_items WHERE id = ?1",
                params![id],
                map_watchlist_item,
            )
            .optional()
            .map_err(|e| AppError::internal(format!("Watchlist okuma hatası: {e}")))
        })
        .await
    }

    pub async fn delete_watchlist_item(&self, id: &str) -> AppResult<bool> {
        let id = id.to_string();
        self.run(move |conn| {
            let deleted = conn
                .execute("DELETE FROM watchlist_items WHERE id = ?1", params![id])
                .map_err(|e| AppError::internal(format!("Watchlist silme hatası: {e}")))?;
            Ok(deleted > 0)
        })
        .await
    }

    pub async fn record_watchlist_snapshot(
        &self,
        watchlist_id: &str,
        report: &ProfileReport,
    ) -> AppResult<WatchlistSnapshot> {
        let now = Utc::now().to_rfc3339();
        let snap = WatchlistSnapshot {
            id: Uuid::new_v4().to_string(),
            watchlist_id: watchlist_id.to_string(),
            captured_at: now.clone(),
            provider_used: report.provider_used.clone(),
            is_demo: report.is_demo,
            followers: report.profile.followers,
            following: report.profile.following,
            total_views: report.profile.total_views,
            total_posts: report.profile.total_posts,
            avg_views: Some(report.analytics.avg_views),
            engagement_rate_pct: Some(report.analytics.engagement_rate_pct),
        };
        let snap_clone = snap.clone();
        let display_name = report.profile.display_name.clone();
        let wid = watchlist_id.to_string();

        self.run(move |conn| {
            conn.execute(
                "INSERT INTO watchlist_snapshots
                 (id, watchlist_id, captured_at, provider_used, is_demo, followers, following, total_views, total_posts, avg_views, engagement_rate_pct)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    snap_clone.id,
                    snap_clone.watchlist_id,
                    snap_clone.captured_at,
                    snap_clone.provider_used,
                    if snap_clone.is_demo { 1 } else { 0 },
                    snap_clone.followers.map(|v| v as i64),
                    snap_clone.following.map(|v| v as i64),
                    snap_clone.total_views.map(|v| v as i64),
                    snap_clone.total_posts.map(|v| v as i64),
                    snap_clone.avg_views.map(|v| v as i64),
                    snap_clone.engagement_rate_pct,
                ],
            )
            .map_err(|e| AppError::internal(format!("Snapshot kayıt hatası: {e}")))?;

            conn.execute(
                "UPDATE watchlist_items
                 SET last_checked_at = ?1, display_name = CASE WHEN ?2 != '' THEN ?2 ELSE display_name END
                 WHERE id = ?3",
                params![now, display_name, wid],
            )
            .map_err(|e| AppError::internal(format!("Watchlist zaman güncelleme hatası: {e}")))?;

            Ok(snap_clone)
        })
        .await
    }

    pub async fn list_watchlist(&self) -> AppResult<Vec<WatchlistItemWithLatest>> {
        self.run(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, platform, target_input, normalized_handle, display_name, interval_minutes, last_checked_at, created_at
                     FROM watchlist_items
                     ORDER BY created_at DESC",
                )
                .map_err(|e| AppError::internal(format!("Watchlist listeleme hatası: {e}")))?;
            let items: Vec<WatchlistItem> = stmt
                .query_map([], map_watchlist_item)
                .map_err(|e| AppError::internal(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::internal(e.to_string()))?;

            let mut snap_stmt = conn
                .prepare(
                    "SELECT id, watchlist_id, captured_at, provider_used, is_demo, followers, following, total_views, total_posts, avg_views, engagement_rate_pct
                     FROM watchlist_snapshots
                     WHERE watchlist_id = ?1
                     ORDER BY captured_at DESC
                     LIMIT 2",
                )
                .map_err(|e| AppError::internal(format!("Snapshot sorgu hatası: {e}")))?;

            let mut count_stmt = conn
                .prepare("SELECT COUNT(*) FROM watchlist_snapshots WHERE watchlist_id = ?1")
                .map_err(|e| AppError::internal(e.to_string()))?;

            let mut result = Vec::with_capacity(items.len());
            for item in items {
                let snaps: Vec<WatchlistSnapshot> = snap_stmt
                    .query_map(params![item.id], map_snapshot)
                    .map_err(|e| AppError::internal(e.to_string()))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| AppError::internal(e.to_string()))?;

                let snapshot_count: u32 = count_stmt
                    .query_row(params![item.id], |r| r.get(0))
                    .unwrap_or(0);

                let latest = snaps.first().cloned();
                let prev = snaps.get(1);

                let (delta_followers, delta_followers_pct, delta_views, delta_er) =
                    compute_snapshot_deltas(latest.as_ref(), prev);

                result.push(WatchlistItemWithLatest {
                    item,
                    latest,
                    delta_followers,
                    delta_followers_pct,
                    delta_views,
                    delta_er,
                    snapshot_count,
                });
            }

            Ok(result)
        })
        .await
    }

    pub async fn list_watchlist_snapshots(
        &self,
        watchlist_id: &str,
        limit: usize,
    ) -> AppResult<Vec<WatchlistSnapshot>> {
        let wid = watchlist_id.to_string();
        let lim = limit.clamp(1, 500) as i64;
        self.run(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, watchlist_id, captured_at, provider_used, is_demo, followers, following, total_views, total_posts, avg_views, engagement_rate_pct
                     FROM watchlist_snapshots
                     WHERE watchlist_id = ?1
                     ORDER BY captured_at ASC
                     LIMIT ?2",
                )
                .map_err(|e| AppError::internal(format!("Snapshot geçmişi hatası: {e}")))?;

            let rows = stmt
                .query_map(params![wid, lim], map_snapshot)
                .map_err(|e| AppError::internal(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::internal(e.to_string()))?;
            Ok(rows)
        })
        .await
    }

    pub async fn list_due_watchlist_items(&self) -> AppResult<Vec<WatchlistItem>> {
        let now = Utc::now();
        self.run(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, platform, target_input, normalized_handle, display_name, interval_minutes, last_checked_at, created_at
                     FROM watchlist_items
                     ORDER BY last_checked_at ASC",
                )
                .map_err(|e| AppError::internal(e.to_string()))?;
            let items: Vec<WatchlistItem> = stmt
                .query_map([], map_watchlist_item)
                .map_err(|e| AppError::internal(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::internal(e.to_string()))?;

            let due = items
                .into_iter()
                .filter(|item| match &item.last_checked_at {
                    None => true,
                    Some(ts) => DateTime::parse_from_rfc3339(ts)
                        .map(|dt| {
                            now.signed_duration_since(dt.with_timezone(&Utc))
                                >= Duration::minutes(item.interval_minutes as i64)
                        })
                        .unwrap_or(true),
                })
                .collect();

            Ok(due)
        })
        .await
    }

    // ---------------- OAuth Accounts & States ----------------

    pub async fn save_oauth_state(
        &self,
        state: &str,
        platform: Platform,
        code_verifier: &str,
    ) -> AppResult<()> {
        let st = state.to_string();
        let ver = code_verifier.to_string();
        let now = Utc::now();
        let created_at = now.to_rfc3339();
        let expires_at = (now + Duration::minutes(15)).to_rfc3339();

        self.run(move |conn| {
            conn.execute(
                "INSERT INTO oauth_states (state, platform, code_verifier, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![st, platform.as_str(), ver, created_at, expires_at],
            )
            .map_err(|e| AppError::internal(format!("OAuth state kaydedilemedi: {e}")))?;
            Ok(())
        })
        .await
    }

    pub async fn take_oauth_state(
        &self,
        state: &str,
        expected_platform: Platform,
    ) -> AppResult<Option<String>> {
        let st = state.to_string();
        let now = Utc::now().to_rfc3339();

        self.run(move |conn| {
            let row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT platform, code_verifier, expires_at FROM oauth_states WHERE state = ?1",
                    params![st],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| AppError::internal(format!("OAuth state okuma hatası: {e}")))?;

            conn.execute("DELETE FROM oauth_states WHERE state = ?1", params![st])
                .ok();

            let Some((plat_str, verifier, expires_at)) = row else {
                return Ok(None);
            };
            if plat_str != expected_platform.as_str() || expires_at <= now {
                return Ok(None);
            }
            Ok(Some(verifier))
        })
        .await
    }

    pub async fn upsert_oauth_account(
        &self,
        platform: Platform,
        external_account_id: String,
        handle: String,
        display_name: String,
        access_token: String,
        refresh_token: Option<String>,
        scopes: String,
        is_demo: bool,
        expires_at: Option<String>,
        cipher: &Cipher,
    ) -> AppResult<OAuthAccountView> {
        let now = Utc::now().to_rfc3339();
        let access_enc = cipher.encrypt(&access_token)?;
        let refresh_enc = match refresh_token {
            Some(rt) if !rt.is_empty() => Some(cipher.encrypt(&rt)?),
            _ => None,
        };

        self.run(move |conn| {
            let existing_id: Option<(String, String)> = conn
                .query_row(
                    "SELECT id, connected_at FROM oauth_accounts
                     WHERE platform = ?1 AND external_account_id = ?2",
                    params![platform.as_str(), external_account_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| AppError::internal(format!("OAuth hesap sorgu hatası: {e}")))?;

            let (id, connected_at) = existing_id.unwrap_or_else(|| (Uuid::new_v4().to_string(), now.clone()));

            conn.execute(
                "INSERT INTO oauth_accounts
                 (id, platform, external_account_id, handle, display_name, access_token_enc, refresh_token_enc, scopes, is_demo, expires_at, connected_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                    handle = excluded.handle,
                    display_name = excluded.display_name,
                    access_token_enc = excluded.access_token_enc,
                    refresh_token_enc = COALESCE(excluded.refresh_token_enc, oauth_accounts.refresh_token_enc),
                    scopes = excluded.scopes,
                    is_demo = excluded.is_demo,
                    expires_at = excluded.expires_at,
                    updated_at = excluded.updated_at",
                params![
                    id,
                    platform.as_str(),
                    external_account_id,
                    handle,
                    display_name,
                    access_enc,
                    refresh_enc,
                    scopes,
                    if is_demo { 1 } else { 0 },
                    expires_at,
                    connected_at,
                    now
                ],
            )
            .map_err(|e| AppError::internal(format!("OAuth hesap kayıt hatası: {e}")))?;

            Ok(OAuthAccountView {
                id,
                platform,
                external_account_id,
                handle,
                display_name,
                scopes,
                is_demo,
                expires_at,
                connected_at,
                updated_at: now,
            })
        })
        .await
    }

    pub async fn list_oauth_accounts(&self) -> AppResult<Vec<OAuthAccountView>> {
        self.run(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, platform, external_account_id, handle, display_name, scopes, is_demo, expires_at, connected_at, updated_at
                     FROM oauth_accounts
                     ORDER BY updated_at DESC",
                )
                .map_err(|e| AppError::internal(format!("OAuth listeleme hatası: {e}")))?;
            let rows = stmt
                .query_map([], map_oauth_view)
                .map_err(|e| AppError::internal(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::internal(e.to_string()))?;
            Ok(rows)
        })
        .await
    }

    pub async fn get_oauth_account_secret(
        &self,
        id: &str,
        cipher: &Cipher,
    ) -> AppResult<Option<OAuthAccountSecret>> {
        let id = id.to_string();
        let row = self
            .run(move |conn| {
                conn.query_row(
                    "SELECT id, platform, external_account_id, handle, display_name, scopes, is_demo, expires_at, connected_at, updated_at, access_token_enc, refresh_token_enc
                     FROM oauth_accounts WHERE id = ?1",
                    params![id],
                    |r| {
                        let view = map_oauth_view(r)?;
                        let acc_enc: String = r.get(10)?;
                        let ref_enc: Option<String> = r.get(11)?;
                        Ok((view, acc_enc, ref_enc))
                    },
                )
                .optional()
                .map_err(|e| AppError::internal(format!("OAuth hesap okuma hatası: {e}")))
            })
            .await?;

        match row {
            Some((view, acc_enc, ref_enc)) => {
                let access_token = cipher.decrypt(&acc_enc)?;
                let refresh_token = match ref_enc {
                    Some(enc) => Some(cipher.decrypt(&enc)?),
                    None => None,
                };
                Ok(Some(OAuthAccountSecret {
                    view,
                    access_token,
                    refresh_token,
                }))
            }
            None => Ok(None),
        }
    }

    pub async fn get_latest_oauth_for_platform(
        &self,
        platform: Platform,
        cipher: &Cipher,
    ) -> AppResult<Option<OAuthAccountSecret>> {
        let row = self
            .run(move |conn| {
                conn.query_row(
                    "SELECT id, platform, external_account_id, handle, display_name, scopes, is_demo, expires_at, connected_at, updated_at, access_token_enc, refresh_token_enc
                     FROM oauth_accounts
                     WHERE platform = ?1 AND is_demo = 0
                     ORDER BY updated_at DESC
                     LIMIT 1",
                    params![platform.as_str()],
                    |r| {
                        let view = map_oauth_view(r)?;
                        let acc_enc: String = r.get(10)?;
                        let ref_enc: Option<String> = r.get(11)?;
                        Ok((view, acc_enc, ref_enc))
                    },
                )
                .optional()
                .map_err(|e| AppError::internal(format!("OAuth platform okuma hatası: {e}")))
            })
            .await?;

        match row {
            Some((view, acc_enc, ref_enc)) => {
                let access_token = cipher.decrypt(&acc_enc)?;
                let refresh_token = match ref_enc {
                    Some(enc) => Some(cipher.decrypt(&enc)?),
                    None => None,
                };
                Ok(Some(OAuthAccountSecret {
                    view,
                    access_token,
                    refresh_token,
                }))
            }
            None => Ok(None),
        }
    }

    pub async fn update_oauth_tokens(
        &self,
        id: &str,
        access_token: &str,
        refresh_token: Option<&str>,
        expires_at: Option<String>,
        cipher: &Cipher,
    ) -> AppResult<()> {
        let id = id.to_string();
        let acc_enc = cipher.encrypt(access_token)?;
        let ref_enc = match refresh_token {
            Some(rt) if !rt.is_empty() => Some(cipher.encrypt(rt)?),
            _ => None,
        };
        let now = Utc::now().to_rfc3339();
        self.run(move |conn| {
            conn.execute(
                "UPDATE oauth_accounts
                 SET access_token_enc = ?1,
                     refresh_token_enc = COALESCE(?2, refresh_token_enc),
                     expires_at = COALESCE(?3, expires_at),
                     updated_at = ?4
                 WHERE id = ?5",
                params![acc_enc, ref_enc, expires_at, now, id],
            )
            .map_err(|e| AppError::internal(format!("OAuth token yenileme hatası: {e}")))?;
            Ok(())
        })
        .await
    }

    pub async fn delete_oauth_account(&self, id: &str) -> AppResult<bool> {
        let id = id.to_string();
        self.run(move |conn| {
            let deleted = conn
                .execute("DELETE FROM oauth_accounts WHERE id = ?1", params![id])
                .map_err(|e| AppError::internal(format!("OAuth hesap silme hatası: {e}")))?;
            Ok(deleted > 0)
        })
        .await
    }

    // ---------------- Settings ----------------

    async fn read_raw_settings_map(&self, cipher: &Cipher) -> AppResult<HashMap<String, String>> {
        let rows = self
            .run(|conn| {
                let mut stmt = conn
                    .prepare("SELECT key, value, is_secret FROM app_settings")
                    .map_err(|e| AppError::internal(format!("Ayar okuma hatası: {e}")))?;
                let out = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)? != 0,
                        ))
                    })
                    .map_err(|e| AppError::internal(e.to_string()))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| AppError::internal(e.to_string()))?;
                Ok(out)
            })
            .await?;

        let mut map = HashMap::new();
        for (k, v, is_secret) in rows {
            if is_secret {
                if let Ok(plain) = cipher.decrypt(&v) {
                    map.insert(k, plain);
                }
            } else {
                map.insert(k, v);
            }
        }
        Ok(map)
    }

    pub async fn is_scheduler_enabled(&self) -> AppResult<bool> {
        self.run(|conn| {
            let val: Option<String> = conn
                .query_row(
                    "SELECT value FROM app_settings WHERE key = 'scheduler_enabled'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| AppError::internal(e.to_string()))?;
            Ok(val.map(|v| v != "false" && v != "0").unwrap_or(true))
        })
        .await
    }

    pub async fn get_cache_ttl_minutes(&self, default_ttl: u64) -> AppResult<u64> {
        self.run(move |conn| {
            let val: Option<String> = conn
                .query_row(
                    "SELECT value FROM app_settings WHERE key = 'cache_ttl_minutes'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| AppError::internal(e.to_string()))?;
            Ok(val
                .and_then(|v| v.parse::<u64>().ok())
                .map(|n| n.clamp(1, 1440))
                .unwrap_or(default_ttl))
        })
        .await
    }

    pub async fn get_platform_runtime_config(
        &self,
        platform: Platform,
        env_defaults: &EnvProviderDefaults,
        cipher: &Cipher,
    ) -> AppResult<PlatformRuntimeConfig> {
        let map = self.read_raw_settings_map(cipher).await?;
        Ok(build_platform_runtime_config(platform, &map, env_defaults))
    }

    pub async fn get_settings_payload(
        &self,
        app_cfg: &AppConfig,
        cipher: &Cipher,
    ) -> AppResult<SettingsPayload> {
        let map = self.read_raw_settings_map(cipher).await?;
        let scheduler_enabled = map
            .get("scheduler_enabled")
            .map(|v| v != "false" && v != "0")
            .unwrap_or(true);
        let default_interval_minutes = map
            .get("default_interval_minutes")
            .and_then(|v| v.parse::<u32>().ok())
            .map(|n| n.clamp(15, 10080))
            .unwrap_or(360);
        let cache_ttl_minutes = map
            .get("cache_ttl_minutes")
            .and_then(|v| v.parse::<u64>().ok())
            .map(|n| n.clamp(1, 1440))
            .unwrap_or(app_cfg.cache_ttl_minutes);

        let yt = build_platform_runtime_config(Platform::Youtube, &map, &app_cfg.env_defaults);
        let ig = build_platform_runtime_config(Platform::Instagram, &map, &app_cfg.env_defaults);
        let tt = build_platform_runtime_config(Platform::Tiktok, &map, &app_cfg.env_defaults);

        Ok(SettingsPayload {
            scheduler_enabled,
            default_interval_minutes,
            cache_ttl_minutes,
            youtube: to_settings_view(&yt),
            instagram: to_settings_view(&ig),
            tiktok: to_settings_view(&tt),
        })
    }

    pub async fn update_settings(
        &self,
        payload: SettingsUpdatePayload,
        app_cfg: &AppConfig,
        cipher: &Cipher,
    ) -> AppResult<SettingsPayload> {
        let mut ops: Vec<(String, Option<String>, bool)> = Vec::new();
        if let Some(enabled) = payload.scheduler_enabled {
            ops.push((
                "scheduler_enabled".to_string(),
                Some(enabled.to_string()),
                false,
            ));
        }
        if let Some(interval) = payload.default_interval_minutes {
            ops.push((
                "default_interval_minutes".to_string(),
                Some(interval.clamp(15, 10080).to_string()),
                false,
            ));
        }
        if let Some(ttl) = payload.cache_ttl_minutes {
            ops.push((
                "cache_ttl_minutes".to_string(),
                Some(ttl.clamp(1, 1440).to_string()),
                false,
            ));
        }

        if let Some(u) = payload.youtube {
            collect_platform_updates(Platform::Youtube, u, cipher, &mut ops)?;
        }
        if let Some(u) = payload.instagram {
            collect_platform_updates(Platform::Instagram, u, cipher, &mut ops)?;
        }
        if let Some(u) = payload.tiktok {
            collect_platform_updates(Platform::Tiktok, u, cipher, &mut ops)?;
        }

        let now = Utc::now().to_rfc3339();
        self.run(move |conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AppError::internal(format!("Ayar transaction hatası: {e}")))?;
            for (k, val_opt, is_secret) in ops {
                match val_opt {
                    Some(v) => {
                        tx.execute(
                            "INSERT INTO app_settings (key, value, is_secret, updated_at)
                             VALUES (?1, ?2, ?3, ?4)
                             ON CONFLICT(key) DO UPDATE SET
                                value = excluded.value,
                                is_secret = excluded.is_secret,
                                updated_at = excluded.updated_at",
                            params![k, v, if is_secret { 1 } else { 0 }, now],
                        )
                        .map_err(|e| AppError::internal(format!("Ayar yazma hatası: {e}")))?;
                    }
                    None => {
                        tx.execute("DELETE FROM app_settings WHERE key = ?1", params![k])
                            .map_err(|e| AppError::internal(format!("Ayar silme hatası: {e}")))?;
                    }
                }
            }
            tx.commit()
                .map_err(|e| AppError::internal(format!("Ayar commit hatası: {e}")))?;
            Ok(())
        })
        .await?;

        self.get_settings_payload(app_cfg, cipher).await
    }
}

fn init_connection(conn: &Connection) -> AppResult<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -4000;
         PRAGMA temp_store = FILE;
         PRAGMA mmap_size = 0;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;

         CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            is_secret INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS inspect_cache (
            cache_key TEXT PRIMARY KEY,
            platform TEXT NOT NULL,
            target_display TEXT NOT NULL,
            provider_used TEXT NOT NULL,
            is_demo INTEGER NOT NULL DEFAULT 0,
            followers INTEGER,
            engagement_rate_pct REAL NOT NULL DEFAULT 0.0,
            report_json TEXT NOT NULL,
            fetched_at TEXT NOT NULL,
            expires_at TEXT NOT NULL
         );

         CREATE INDEX IF NOT EXISTS idx_inspect_cache_expires ON inspect_cache(expires_at);
         CREATE INDEX IF NOT EXISTS idx_inspect_cache_fetched ON inspect_cache(fetched_at DESC);

         CREATE TABLE IF NOT EXISTS watchlist_items (
            id TEXT PRIMARY KEY,
            platform TEXT NOT NULL,
            target_input TEXT NOT NULL,
            normalized_handle TEXT NOT NULL,
            display_name TEXT NOT NULL,
            interval_minutes INTEGER NOT NULL DEFAULT 360,
            last_checked_at TEXT,
            created_at TEXT NOT NULL
         );

         CREATE UNIQUE INDEX IF NOT EXISTS idx_watchlist_platform_handle
            ON watchlist_items(platform, lower(normalized_handle));

         CREATE TABLE IF NOT EXISTS watchlist_snapshots (
            id TEXT PRIMARY KEY,
            watchlist_id TEXT NOT NULL REFERENCES watchlist_items(id) ON DELETE CASCADE,
            captured_at TEXT NOT NULL,
            provider_used TEXT NOT NULL,
            is_demo INTEGER NOT NULL DEFAULT 0,
            followers INTEGER,
            following INTEGER,
            total_views INTEGER,
            total_posts INTEGER,
            avg_views INTEGER,
            engagement_rate_pct REAL
         );

         CREATE INDEX IF NOT EXISTS idx_watchlist_snapshots_wid_time
            ON watchlist_snapshots(watchlist_id, captured_at DESC);

         CREATE TABLE IF NOT EXISTS oauth_accounts (
            id TEXT PRIMARY KEY,
            platform TEXT NOT NULL,
            external_account_id TEXT NOT NULL,
            handle TEXT NOT NULL,
            display_name TEXT NOT NULL,
            access_token_enc TEXT NOT NULL,
            refresh_token_enc TEXT,
            scopes TEXT NOT NULL,
            is_demo INTEGER NOT NULL DEFAULT 0,
            expires_at TEXT,
            connected_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
         );

         CREATE UNIQUE INDEX IF NOT EXISTS idx_oauth_platform_ext
            ON oauth_accounts(platform, external_account_id);

         CREATE TABLE IF NOT EXISTS oauth_states (
            state TEXT PRIMARY KEY,
            platform TEXT NOT NULL,
            code_verifier TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL
         );",
    )
    .map_err(|e| AppError::internal(format!("SQLite şema başlatılamadı: {e}")))?;

    Ok(())
}

fn map_watchlist_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<WatchlistItem> {
    let plat_str: String = r.get(1)?;
    Ok(WatchlistItem {
        id: r.get(0)?,
        platform: Platform::from_str(&plat_str).unwrap_or(Platform::Youtube),
        target_input: r.get(2)?,
        normalized_handle: r.get(3)?,
        display_name: r.get(4)?,
        interval_minutes: r.get::<_, i64>(5)? as u32,
        last_checked_at: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn map_snapshot(r: &rusqlite::Row<'_>) -> rusqlite::Result<WatchlistSnapshot> {
    let to_u64 = |idx: usize| -> rusqlite::Result<Option<u64>> {
        let val: Option<i64> = r.get(idx)?;
        Ok(val.and_then(|v| u64::try_from(v).ok()))
    };
    Ok(WatchlistSnapshot {
        id: r.get(0)?,
        watchlist_id: r.get(1)?,
        captured_at: r.get(2)?,
        provider_used: r.get(3)?,
        is_demo: r.get::<_, i64>(4)? != 0,
        followers: to_u64(5)?,
        following: to_u64(6)?,
        total_views: to_u64(7)?,
        total_posts: to_u64(8)?,
        avg_views: to_u64(9)?,
        engagement_rate_pct: r.get(10)?,
    })
}

fn map_oauth_view(r: &rusqlite::Row<'_>) -> rusqlite::Result<OAuthAccountView> {
    let plat_str: String = r.get(1)?;
    Ok(OAuthAccountView {
        id: r.get(0)?,
        platform: Platform::from_str(&plat_str).unwrap_or(Platform::Youtube),
        external_account_id: r.get(2)?,
        handle: r.get(3)?,
        display_name: r.get(4)?,
        scopes: r.get(5)?,
        is_demo: r.get::<_, i64>(6)? != 0,
        expires_at: r.get(7)?,
        connected_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

pub fn compute_snapshot_deltas(
    latest: Option<&WatchlistSnapshot>,
    prev: Option<&WatchlistSnapshot>,
) -> (Option<i64>, Option<f64>, Option<i64>, Option<f64>) {
    let (Some(cur), Some(old)) = (latest, prev) else {
        return (None, None, None, None);
    };

    let delta_followers = match (cur.followers, old.followers) {
        (Some(c), Some(o)) => Some(c as i64 - o as i64),
        _ => None,
    };
    let delta_followers_pct = match (cur.followers, old.followers) {
        (Some(c), Some(o)) if o > 0 => {
            let pct = ((c as f64 - o as f64) / o as f64) * 100.0;
            Some((pct * 100.0).round() / 100.0)
        }
        _ => None,
    };
    let delta_views = match (cur.total_views, old.total_views) {
        (Some(c), Some(o)) => Some(c as i64 - o as i64),
        _ => None,
    };
    let delta_er = match (cur.engagement_rate_pct, old.engagement_rate_pct) {
        (Some(c), Some(o)) => Some(((c - o) * 100.0).round() / 100.0),
        _ => None,
    };

    (delta_followers, delta_followers_pct, delta_views, delta_er)
}

fn build_platform_runtime_config(
    platform: Platform,
    map: &HashMap<String, String>,
    env: &EnvProviderDefaults,
) -> PlatformRuntimeConfig {
    let p = platform.as_str();
    let get = |field: &str| -> Option<String> {
        map.get(&format!("{p}.{field}"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let mode = get("mode")
        .and_then(|m| ProviderMode::from_str(&m).ok())
        .unwrap_or_else(|| match platform {
            Platform::Youtube => {
                if env.youtube_api_key.is_some() {
                    ProviderMode::Official
                } else {
                    ProviderMode::Demo
                }
            }
            Platform::Instagram => {
                if env.instagram_access_token.is_some() && env.instagram_ig_user_id.is_some() {
                    ProviderMode::Official
                } else if env.scrapecreators_api_key.is_some() {
                    ProviderMode::ScrapeCreators
                } else {
                    ProviderMode::Demo
                }
            }
            Platform::Tiktok => {
                if env.scrapecreators_api_key.is_some() {
                    ProviderMode::ScrapeCreators
                } else {
                    ProviderMode::Demo
                }
            }
        });

    let official_api_key = get("official_api_key").or_else(|| match platform {
        Platform::Youtube => env.youtube_api_key.clone(),
        Platform::Instagram => env.instagram_access_token.clone(),
        Platform::Tiktok => None,
    });

    let official_user_id = get("official_user_id").or_else(|| match platform {
        Platform::Instagram => env.instagram_ig_user_id.clone(),
        _ => None,
    });

    let oauth_client_id = get("oauth_client_id").or_else(|| match platform {
        Platform::Youtube => env.youtube_oauth_client_id.clone(),
        Platform::Instagram => env.instagram_app_id.clone(),
        Platform::Tiktok => env.tiktok_client_key.clone(),
    });

    let oauth_client_secret = get("oauth_client_secret").or_else(|| match platform {
        Platform::Youtube => env.youtube_oauth_client_secret.clone(),
        Platform::Instagram => env.instagram_app_secret.clone(),
        Platform::Tiktok => env.tiktok_client_secret.clone(),
    });

    let third_party_api_key = get("third_party_api_key").or_else(|| match mode {
        ProviderMode::ScrapeCreators => env.scrapecreators_api_key.clone(),
        ProviderMode::RapidApi => env.rapidapi_key.clone(),
        ProviderMode::Apify => env.apify_api_token.clone(),
        _ => env
            .scrapecreators_api_key
            .clone()
            .or_else(|| env.rapidapi_key.clone())
            .or_else(|| env.apify_api_token.clone()),
    });

    let rapidapi_host = get("rapidapi_host").or_else(|| match platform {
        Platform::Youtube => Some("youtube-v31.p.rapidapi.com".to_string()),
        Platform::Instagram => Some("instagram-scraper-api2.p.rapidapi.com".to_string()),
        Platform::Tiktok => Some("tiktok-scraper7.p.rapidapi.com".to_string()),
    });

    let rapidapi_path = get("rapidapi_path");
    let apify_actor_id = get("apify_actor_id").or_else(|| match platform {
        Platform::Youtube => Some("streamers~youtube-scraper".to_string()),
        Platform::Instagram => Some("apify~instagram-profile-scraper".to_string()),
        Platform::Tiktok => Some("clockworks~tiktok-profile-scraper".to_string()),
    });
    let custom_endpoint_template = get("custom_endpoint_template");

    PlatformRuntimeConfig {
        mode,
        official_api_key,
        official_user_id,
        oauth_client_id,
        oauth_client_secret,
        third_party_api_key,
        rapidapi_host,
        rapidapi_path,
        apify_actor_id,
        custom_endpoint_template,
    }
}

fn to_settings_view(cfg: &PlatformRuntimeConfig) -> PlatformSettingsView {
    let mask_opt = |s: &Option<String>| -> Option<String> {
        s.as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(mask_secret)
    };
    PlatformSettingsView {
        mode: cfg.mode,
        official_api_key_masked: mask_opt(&cfg.official_api_key),
        has_official_api_key: cfg
            .official_api_key
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        official_user_id: cfg.official_user_id.clone(),
        oauth_client_id: cfg.oauth_client_id.clone(),
        oauth_client_secret_masked: mask_opt(&cfg.oauth_client_secret),
        has_oauth_client_secret: cfg
            .oauth_client_secret
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        third_party_api_key_masked: mask_opt(&cfg.third_party_api_key),
        has_third_party_api_key: cfg
            .third_party_api_key
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        rapidapi_host: cfg.rapidapi_host.clone(),
        rapidapi_path: cfg.rapidapi_path.clone(),
        apify_actor_id: cfg.apify_actor_id.clone(),
        custom_endpoint_template: cfg.custom_endpoint_template.clone(),
    }
}

fn collect_platform_updates(
    platform: Platform,
    u: PlatformSettingsUpdate,
    cipher: &Cipher,
    ops: &mut Vec<(String, Option<String>, bool)>,
) -> AppResult<()> {
    let p = platform.as_str();
    if let Some(mode) = u.mode {
        ops.push((
            format!("{p}.mode"),
            Some(mode.as_str().to_string()),
            false,
        ));
    }

    let push_plain = |field: &str, val: Option<String>, ops: &mut Vec<(String, Option<String>, bool)>| {
        if let Some(v) = val {
            let trimmed = v.trim().to_string();
            if trimmed.is_empty() {
                ops.push((format!("{p}.{field}"), None, false));
            } else {
                ops.push((format!("{p}.{field}"), Some(trimmed), false));
            }
        }
    };

    push_plain("official_user_id", u.official_user_id, ops);
    push_plain("oauth_client_id", u.oauth_client_id, ops);
    push_plain("rapidapi_host", u.rapidapi_host, ops);
    push_plain("rapidapi_path", u.rapidapi_path, ops);
    push_plain("apify_actor_id", u.apify_actor_id, ops);
    push_plain("custom_endpoint_template", u.custom_endpoint_template, ops);

    let push_secret = |field: &str,
                       val: Option<String>,
                       clear: Option<bool>,
                       ops: &mut Vec<(String, Option<String>, bool)>|
     -> AppResult<()> {
        if clear == Some(true) {
            ops.push((format!("{p}.{field}"), None, true));
            return Ok(());
        }
        if let Some(v) = val {
            let trimmed = v.trim();
            if !trimmed.is_empty() && !is_masked_placeholder(trimmed) {
                let enc = cipher.encrypt(trimmed)?;
                ops.push((format!("{p}.{field}"), Some(enc), true));
            }
        }
        Ok(())
    };

    push_secret(
        "official_api_key",
        u.official_api_key,
        u.clear_official_api_key,
        ops,
    )?;
    push_secret(
        "oauth_client_secret",
        u.oauth_client_secret,
        u.clear_oauth_client_secret,
        ops,
    )?;
    push_secret(
        "third_party_api_key",
        u.third_party_api_key,
        u.clear_third_party_api_key,
        ops,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DerivedAnalytics, ParsedTarget, ProfileMetrics, TargetKind};

    fn sample_report(followers: u64, views: u64, er: f64) -> ProfileReport {
        ProfileReport {
            cache_key: "youtube:profile:barisozcan".into(),
            platform: Platform::Youtube,
            provider_used: "demo_simulator".into(),
            is_demo: true,
            cached: false,
            fetched_at: Utc::now().to_rfc3339(),
            target: ParsedTarget {
                platform: Platform::Youtube,
                kind: TargetKind::Profile,
                handle: Some("barisozcan".into()),
                target_id: "barisozcan".into(),
                original_url: "https://youtube.com/@barisozcan".into(),
            },
            profile: ProfileMetrics {
                id: "UC123".into(),
                handle: "barisozcan".into(),
                display_name: "Barış Özcan".into(),
                bio: "Hikaye anlatıcısı".into(),
                avatar_url: None,
                profile_url: "https://youtube.com/@barisozcan".into(),
                verified: true,
                followers: Some(followers),
                following: None,
                total_views: Some(views),
                total_posts: Some(450),
                country: Some("TR".into()),
                category: Some("Education".into()),
            },
            analytics: DerivedAnalytics {
                engagement_rate_pct: er,
                avg_views: 120_000,
                ..Default::default()
            },
            contents: vec![],
            comments: vec![],
        }
    }

    #[tokio::test]
    async fn sqlite_settings_cache_and_watchlist_deltas() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        let cipher = Cipher::from_test_secret("unit-test-secret");
        let cfg = AppConfig {
            bind_addr: "0.0.0.0:8080".into(),
            database_path: PathBuf::from(":memory:"),
            public_base_url: "http://localhost:8080".into(),
            app_admin_password: None,
            app_api_token: None,
            app_secret_key: None,
            tokio_worker_threads: 2,
            cache_ttl_minutes: 15,
            max_concurrent_upstream: 4,
            env_defaults: EnvProviderDefaults::default(),
        };

        let updated = db
            .update_settings(
                SettingsUpdatePayload {
                    scheduler_enabled: Some(false),
                    youtube: Some(PlatformSettingsUpdate {
                        mode: Some(ProviderMode::Official),
                        official_api_key: Some("AIzaTestKey998877".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                &cfg,
                &cipher,
            )
            .await
            .unwrap();

        assert!(!updated.scheduler_enabled);
        assert_eq!(updated.youtube.mode, ProviderMode::Official);
        assert!(updated.youtube.has_official_api_key);
        assert_eq!(
            updated.youtube.official_api_key_masked.as_deref(),
            Some("AIza••••8877")
        );

        let rt_cfg = db
            .get_platform_runtime_config(Platform::Youtube, &cfg.env_defaults, &cipher)
            .await
            .unwrap();
        assert_eq!(rt_cfg.official_api_key.as_deref(), Some("AIzaTestKey998877"));

        let report1 = sample_report(100_000, 1_000_000, 4.2);
        db.put_cached_report(&report1, 15).await.unwrap();
        let cached = db.get_cached_report(&report1.cache_key).await.unwrap().unwrap();
        assert!(cached.cached);
        assert_eq!(cached.profile.followers, Some(100_000));

        let item = db
            .upsert_watchlist_item(
                Platform::Youtube,
                "@barisozcan".into(),
                "barisozcan".into(),
                "Barış Özcan".into(),
                60,
            )
            .await
            .unwrap();

        db.record_watchlist_snapshot(&item.id, &report1).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        let report2 = sample_report(105_000, 1_080_000, 4.7);
        db.record_watchlist_snapshot(&item.id, &report2).await.unwrap();

        let list = db.list_watchlist().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].snapshot_count, 2);
        assert_eq!(list[0].delta_followers, Some(5_000));
        assert_eq!(list[0].delta_followers_pct, Some(5.0));
        assert_eq!(list[0].delta_views, Some(80_000));
        assert_eq!(list[0].delta_er, Some(0.5));
    }
}
