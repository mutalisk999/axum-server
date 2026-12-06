use std::net::SocketAddr;

use axum_server::{app, config, database, thread_task, utils};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Convenience CLI: `axum-server encrypt <config_pass> <plaintext>` prints
    // the AES-256-GCM encrypted hex for .env.* (mirrors the Python README).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("encrypt") {
        let pass = args.get(2).cloned().unwrap_or_default();
        let plain = args.get(3).cloned().unwrap_or_default();
        if pass.is_empty() || plain.is_empty() {
            eprintln!("usage: axum-server encrypt <config_pass> <plaintext>");
            std::process::exit(2);
        }
        let aes = utils::crypto_tools::AesGcm::new(pass.as_bytes());
        println!("{}", aes.encrypt(plain.as_bytes())?);
        return Ok(());
    }

    dotenvy::from_filename(".env").ok();
    let use_config = std::env::var("USE_CONFIG").unwrap_or_else(|_| "development".to_string());
    let config = config::Config::load(&use_config);

    let _guard = utils::logger::init(&config.log_level, &config.log_file_name);
    tracing::info!(
        "Logger initialized (level={}, file={})",
        config.log_level,
        config.log_file_name
    );

    let config_pass = std::env::var("CONFIG_PASS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            rpassword::prompt_password("input config password: ").unwrap_or_default()
        });

    let server_host = config.server_host.clone();
    let server_port = config.server_port;

    let state = app::create_app_state(config, &config_pass).await?;

    // Best-effort migrations: apply on startup if the DB is reachable; a down
    // DB logs and is skipped (degrade, don't crash).
    if let Some(pool) = &state.db {
        if let Err(e) = database::run_migrations(pool).await {
            tracing::warn!("Database migrations skipped/failed: {e}");
        }
    }

    let tasks = thread_task::TaskManager::new();
    tasks
        .start("sample_task", "Sample Task", |token| {
            thread_task::sample_task(token)
        })
        .await;

    let router = app::build_router(state.clone());
    let addr: SocketAddr = format!("{server_host}:{server_port}").parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on http://{addr}");

    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(tasks.clone()))
    .await?;

    Ok(())
}

/// Wait for Ctrl-C or (on Unix) SIGTERM, then stop background tasks. SIGTERM is
/// what `docker stop` / systemd / Kubernetes send, so handling it is required
/// for graceful shutdown in containers.
async fn shutdown_signal(tasks: thread_task::TaskManager) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::error!("failed to install SIGTERM handler: {e}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("Shutdown signal received");
    tasks.stop_all().await;
    tracing::info!("Shutdown complete");
}