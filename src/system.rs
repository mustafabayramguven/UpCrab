use crate::db::Database;
use crate::error::AppResult;
use crate::models::SystemTelemetry;
use std::fs;
use std::path::Path;
use std::time::Instant;

fn read_proc_memory_mb() -> (f64, f64) {
    let Ok(status) = fs::read_to_string("/proc/self/status") else {
        return (0.0, 0.0);
    };
    let mut rss_kb: f64 = 0.0;
    let mut hwm_kb: f64 = 0.0;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss_kb = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            hwm_kb = parse_kb(rest);
        }
    }
    (
        ((rss_kb / 1024.0) * 100.0).round() / 100.0,
        ((hwm_kb / 1024.0) * 100.0).round() / 100.0,
    )
}

fn parse_kb(s: &str) -> f64 {
    s.split_whitespace()
        .next()
        .and_then(|num| num.parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn file_size_kb(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len() / 1024).unwrap_or(0)
}

pub async fn collect_telemetry(
    db: &Database,
    started_at: Instant,
    tokio_workers: usize,
    auth_enabled: bool,
) -> AppResult<SystemTelemetry> {
    let (rss_mb, peak_rss_mb) = read_proc_memory_mb();
    let db_path = db.db_path().to_path_buf();
    let wal_path = db_path.with_extension("db-wal");
    let db_size_kb = file_size_kb(&db_path);
    let wal_size_kb = if wal_path.exists() {
        file_size_kb(&wal_path)
    } else {
        let mut s = db_path.as_os_str().to_os_string();
        s.push("-wal");
        file_size_kb(Path::new(&s))
    };

    let (cache_entries, watchlist_count, oauth_accounts_count) = db.table_counts().await?;

    Ok(SystemTelemetry {
        version: env!("CARGO_PKG_VERSION").to_string(),
        arch: std::env::consts::ARCH.to_string(),
        uptime_seconds: started_at.elapsed().as_secs(),
        rss_mb,
        peak_rss_mb,
        ram_budget_mb: 1024.0,
        db_size_kb,
        wal_size_kb,
        cache_entries,
        watchlist_count,
        oauth_accounts_count,
        tokio_workers,
        auth_enabled,
    })
}
