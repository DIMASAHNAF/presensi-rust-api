#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::sync::Arc;
use tracing::{error, info};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use presensi_rust_api::{build_router, config::AppConfig, db, state::AppState};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "presensi_rust_api=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = match AppConfig::from_env() {
        Ok(cfg) => cfg,
        Err(err) => {
            error!("Konfigurasi tidak valid: {err}");
            std::process::exit(1);
        }
    };

    info!(
        "Inisialisasi Presensi Rust API v2 (port {}, max_conns={}, nfs_root={})",
        config.port, config.max_open_conns, config.nfs_root
    );

    let pool = db::create_pool(
        &config.database_url,
        config.max_open_conns,
        config.max_idle_conns,
    )
    .await?;

    let state = Arc::new(AppState::new(pool, config.clone()));
    let app = build_router(state);

    let bind_host = std::env::var("BIND_HOST")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let addr: SocketAddr = format!("{bind_host}:{}", config.port).parse()?;
    info!("Presensi Rust API v2 aktif di http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    info!("Menerima sinyal shutdown, menutup server dengan aman...");
}
