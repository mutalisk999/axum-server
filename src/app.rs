use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use sqlx::mysql::{MySqlPool, MySqlPoolOptions};

use crate::config::Config;
use crate::utils::authentication::AuthHandler;
use crate::utils::crypto_tools::AesGcm;
use crate::utils::redis_client::RedisClient;

pub struct AppState {
    pub config: Config,
    pub redis: RedisClient,
    pub db: Option<MySqlPool>,
    pub auth: AuthHandler,
    /// In-memory sliding-window fallback for the rate limiter.
    pub rate_store: Mutex<HashMap<String, Vec<Instant>>>,
    #[cfg(feature = "etcd")]
    pub etcd: Option<crate::utils::etcd_client::EtcdClient>,
}

pub type SharedState = Arc<AppState>;

pub async fn create_app_state(config: Config, config_pass: &str) -> anyhow::Result<SharedState> {
    // Redis never raises on a down backend; it degrades (mirrors Python).
    let redis = RedisClient::new(&config).await;

    let aes = AesGcm::new(config_pass.as_bytes());

    let db_pass_enc = config
        .database_pass
        .clone()
        .ok_or_else(|| anyhow::anyhow!("DATABASE_PASS is not set in the environment"))?;
    let jwt_enc = config
        .jwt_secret
        .clone()
        .ok_or_else(|| anyhow::anyhow!("JWT_SECRET is not set in the environment"))?;

    let database_pass = aes.decrypt(&db_pass_enc).map_err(|e| {
        anyhow::anyhow!(
            "Cannot decrypt DATABASE_PASS - check the config password and that the \
             env value is AES-256-GCM encrypted hex. ({e})"
        )
    })?;
    let jwt_secret = aes.decrypt(&jwt_enc).map_err(|e| {
        anyhow::anyhow!(
            "Cannot decrypt JWT_SECRET - check the config password and that the \
             env value is AES-256-GCM encrypted hex. ({e})"
        )
    })?;

    if jwt_secret.len() < 32 {
        tracing::warn!(
            "JWT_SECRET is shorter than 32 bytes - HMAC-SHA256 keys should be at least 32 bytes."
        );
    }

    let mut auth = AuthHandler::new();
    auth.initialize(jwt_secret);

    let db = build_db_pool(&config, &database_pass);

    #[cfg(feature = "etcd")]
    let etcd = build_etcd(&config).await;

    Ok(Arc::new(AppState {
        config,
        redis,
        db,
        auth,
        rate_store: Mutex::new(HashMap::new()),
        #[cfg(feature = "etcd")]
        etcd,
    }))
}

fn build_db_pool(config: &Config, password: &str) -> Option<MySqlPool> {
    let (user, name) = match (config.database_user.clone(), config.database_name.clone()) {
        (Some(u), Some(n)) => (u, n),
        _ => {
            tracing::warn!(
                "Database not configured (DATABASE_USER/DATABASE_NAME missing); DB pool not created"
            );
            return None;
        }
    };
    let url = format!(
        "mysql://{}:{}@{}:{}/{}",
        user, password, config.database_host, config.database_port, name
    );
    // connect_lazy: no connection is opened until the first query, matching the
    // "degrade, don't crash at startup" philosophy of the Python app.
    match MySqlPoolOptions::new()
        .max_connections(config.database_pool_size)
        .connect_lazy(&url)
    {
        Ok(pool) => {
            tracing::info!(
                "MySQL pool created (max_connections={})",
                config.database_pool_size
            );
            Some(pool)
        }
        Err(e) => {
            tracing::error!("Failed to create MySQL pool: {e}");
            None
        }
    }
}

#[cfg(feature = "etcd")]
async fn build_etcd(config: &Config) -> Option<crate::utils::etcd_client::EtcdClient> {
    if !config.etcd_enabled {
        return None;
    }
    match crate::utils::etcd_client::EtcdClient::connect(
        &config.etcd_host,
        config.etcd_port,
        config.etcd_username.clone(),
        config.etcd_password.clone(),
        config.etcd_lease_ttl,
    )
    .await
    {
        Ok(c) => {
            tracing::info!("etcd client connected");
            Some(c)
        }
        Err(e) => {
            tracing::warn!("etcd not available at startup: {e}");
            None
        }
    }
}

pub fn build_router(state: SharedState) -> axum::Router {
    use axum::http::{header, HeaderValue, Method};
    use tower_http::cors::CorsLayer;
    use tower_http::trace::TraceLayer;

    let origins: Vec<HeaderValue> = state
        .config
        .cors_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();

    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .allow_credentials(true);

    axum::Router::new()
        .nest("/api", crate::controller::api_router())
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Build an AppState for tests: no DB, Redis disabled, auth initialized with a
/// known secret, mock auth enabled. Keeps HTTP integration tests infra-free.
#[doc(hidden)]
pub fn test_state(jwt_secret: &str) -> SharedState {
    let config = Config::test_default();
    let mut auth = AuthHandler::new();
    auth.initialize(jwt_secret.to_string());
    Arc::new(AppState {
        config,
        redis: RedisClient::disabled(),
        db: None,
        auth,
        rate_store: Mutex::new(HashMap::new()),
        #[cfg(feature = "etcd")]
        etcd: None,
    })
}

/// Build an AppState wired to a real MySQL pool (used by DB integration tests).
/// Redis is disabled and auth is initialized with a known secret.
#[doc(hidden)]
pub fn test_state_with_db(jwt_secret: &str, db: MySqlPool) -> SharedState {
    let config = Config::test_default();
    let mut auth = AuthHandler::new();
    auth.initialize(jwt_secret.to_string());
    Arc::new(AppState {
        config,
        redis: RedisClient::disabled(),
        db: Some(db),
        auth,
        rate_store: Mutex::new(HashMap::new()),
        #[cfg(feature = "etcd")]
        etcd: None,
    })
}
