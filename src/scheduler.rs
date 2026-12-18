use crate::crypto::Cipher;
use crate::db::Database;
use crate::parser::parse_target;
use crate::providers::ProviderHub;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

pub fn spawn_scheduler(
    db: Database,
    providers: ProviderHub,
    cipher: Cipher,
    cache_ttl_default: u64,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        // Skip first immediate tick to keep startup lean
        interval.tick().await;

        loop {
            tokio::select! {
                _ = interval.tick() => {
                    if let Err(err) = run_tick(&db, &providers, &cipher, cache_ttl_default).await {
                        tracing::warn!(error = %err, "zamanlayıcı turunda hata oluştu");
                    }
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        tracing::info!("arka plan zamanlayıcı kapatılıyor");
                        break;
                    }
                }
            }
        }
    });
}

async fn run_tick(
    db: &Database,
    providers: &ProviderHub,
    cipher: &Cipher,
    cache_ttl_default: u64,
) -> Result<(), String> {
    let _ = db.prune_expired_cache_and_states().await;

    let enabled = db
        .is_scheduler_enabled()
        .await
        .map_err(|e| e.to_string())?;
    if !enabled {
        return Ok(());
    }

    let due_items = db
        .list_due_watchlist_items()
        .await
        .map_err(|e| e.to_string())?;
    if due_items.is_empty() {
        return Ok(());
    }

    let ttl = db
        .get_cache_ttl_minutes(cache_ttl_default)
        .await
        .unwrap_or(cache_ttl_default);

    // Sequential refresh (1 at a time) to guarantee low peak RSS on 1 GB VPS
    for item in due_items {
        let Ok(target) = parse_target(&item.target_input, Some(item.platform)) else {
            continue;
        };
        match providers.inspect(&target, false, db, cipher).await {
            Ok(report) => {
                let _ = db.put_cached_report(&report, ttl).await;
                if let Err(e) = db.record_watchlist_snapshot(&item.id, &report).await {
                    tracing::warn!(watchlist_id = %item.id, error = %e, "snapshot kaydedilemedi");
                }
            }
            Err(e) => {
                tracing::warn!(
                    watchlist_id = %item.id,
                    platform = %item.platform,
                    error = %e,
                    "otomatik watchlist güncellemesi başarısız"
                );
            }
        }
    }

    let _ = Arc::strong_count(&providers.config);
    Ok(())
}
