use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

/// Initialize tracing with a console layer and a rolling file layer under
/// `logs/<file_name>`. Returns the WorkerGuard that must be kept alive for the
/// non-blocking writer to flush (mirrors the Python RotatingFileHandler setup).
pub fn init(level: &str, file_name: &str) -> WorkerGuard {
    std::fs::create_dir_all("logs").ok();
    let appender = tracing_appender::rolling::never("logs", file_name);
    let (non_blocking, guard) = tracing_appender::non_blocking(appender);

    let lvl = level.to_lowercase();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("{lvl},sqlx=warn,hyper=warn")));

    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_target(false))
        .with(fmt::layer().with_ansi(false).with_writer(non_blocking))
        .init();

    guard
}
