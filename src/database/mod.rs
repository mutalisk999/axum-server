use sqlx::MySqlPool;

/// Simple connectivity probe.
#[allow(dead_code)]
pub async fn health_check(pool: &MySqlPool) -> bool {
    sqlx::query("SELECT 1").execute(pool).await.is_ok()
}

/// Apply embedded migrations from ./migrations. Called best-effort at startup;
/// a down DB surfaces as an Err the caller logs and ignores.
pub async fn run_migrations(pool: &MySqlPool) -> anyhow::Result<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    tracing::info!("Database migrations applied");
    Ok(())
}
