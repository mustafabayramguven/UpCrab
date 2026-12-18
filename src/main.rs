mod analytics;
mod auth;
mod config;
mod crypto;
mod db;
mod error;
mod models;
mod parser;
mod providers;
mod routes;
mod scheduler;
mod system;

use crate::auth::AuthContext;
use crate::config::AppConfig;
use crate::crypto::Cipher;
use crate::db::Database;
use crate::providers::ProviderHub;
use crate::routes::{build_router, AppState};
use axum::http::{header, HeaderValue};
use std::sync::Arc;
use std::time::Instant;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tower_http::compression::CompressionLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

fn main() {
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("sosyalpulse=info,tower_http=warn")),
        )
        .init();

    let config = Arc::new(AppConfig::from_env());

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(config.tokio_worker_threads)
        .enable_all()
        .thread_name("sosyalpulse-worker")
        .build()
        .expect("Tokio runtime başlatılamadı");

    if let Err(err) = rt.block_on(run_server(config)) {
        tracing::error!(error = %err, "SosyalPulse sunucusu başlatılamadı");
        std::process::exit(1);
    }
}

async fn run_server(config: Arc<AppConfig>) -> Result<(), Box<dyn std::error::Error>> {
    let cipher = Cipher::from_secret_or_file(
        config.app_secret_key.as_deref(),
        &config.database_path,
    )?;
    let db = Database::open(&config.database_path)?;
    let providers = ProviderHub::new(Arc::clone(&config))?;
    let auth = AuthContext {
        config: Arc::clone(&config),
        cipher: cipher.clone(),
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    scheduler::spawn_scheduler(
        db.clone(),
        providers.clone(),
        cipher.clone(),
        config.cache_ttl_minutes,
        shutdown_rx,
    );

    let state = AppState {
        config: Arc::clone(&config),
        db,
        cipher,
        providers,
        auth,
        started_at: Instant::now(),
    };

    let app = build_router(state)
        .layer(RequestBodyLimitLayer::new(2 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(TraceLayer::new_for_http());

    let listener = TcpListener::bind(&config.bind_addr).await?;
    tracing::info!(
        bind_addr = %config.bind_addr,
        workers = config.tokio_worker_threads,
        auth_enabled = config.auth_enabled(),
        db = %config.database_path.display(),
        "SosyalPulse hazır ve dinlemede"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(shutdown_tx))
        .await?;

    Ok(())
}

async fn shutdown_signal(shutdown_tx: watch::Sender<bool>) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    let _ = shutdown_tx.send(true);
}
