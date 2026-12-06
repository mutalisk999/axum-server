use std::str::FromStr;

#[derive(Clone, Debug)]
pub struct Config {
    pub jwt_secret: Option<String>,

    pub database_user: Option<String>,
    pub database_pass: Option<String>,
    pub database_host: String,
    pub database_port: u16,
    pub database_name: Option<String>,
    pub database_charset: String,
    pub database_pool_size: u32,

    pub redis_mode: String,
    pub redis_url: String,
    pub redis_password: Option<String>,
    pub redis_sentinels: Option<String>,
    pub redis_sentinel_master: Option<String>,
    pub redis_sentinel_password: Option<String>,
    pub redis_cluster_nodes: Option<String>,

    pub etcd_enabled: bool,
    pub etcd_host: String,
    pub etcd_port: u16,
    pub etcd_protocol: String,
    pub etcd_username: Option<String>,
    pub etcd_password: Option<String>,
    pub etcd_timeout: Option<u64>,
    pub etcd_lease_ttl: i64,

    pub cors_origins: Vec<String>,
    pub server_host: String,
    pub server_port: u16,
    pub rate_limit_trusted_proxy_hops: usize,
    pub mock_auth_enabled: bool,

    pub log_file_name: String,
    pub log_level: String,
    pub log_file_size: u64,
    pub log_backup_count: usize,
}

fn get(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.is_empty())
}

fn get_or(key: &str, default: &str) -> String {
    get(key).unwrap_or_else(|| default.to_string())
}

fn get_parse<T: FromStr>(key: &str, default: T) -> T {
    get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn get_bool(key: &str, default: bool) -> bool {
    match get(key) {
        Some(v) => matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        None => default,
    }
}

fn parse_origins(default: Vec<String>) -> Vec<String> {
    match get("CORS_ORIGINS") {
        Some(v) => {
            let v = v.trim().to_string();
            if v.starts_with('[') {
                serde_json::from_str::<Vec<String>>(&v).unwrap_or(default)
            } else {
                v.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
        }
        None => default,
    }
}

impl Config {
    pub fn load(use_config: &str) -> Self {
        let env_file = match use_config {
            "production" | "prod" => ".env.prod",
            "testing" | "test" => ".env.testing",
            _ => ".env.dev",
        };
        dotenvy::from_filename(env_file).ok();

        let is_prod = matches!(use_config, "production" | "prod");

        Config {
            jwt_secret: get("JWT_SECRET"),
            database_user: get("DATABASE_USER"),
            database_pass: get("DATABASE_PASS"),
            database_host: get_or("DATABASE_HOST", "localhost"),
            database_port: get_parse("DATABASE_PORT", 3306u16),
            database_name: get("DATABASE_NAME"),
            database_charset: get_or("DATABASE_CHARSET", "utf8mb4"),
            database_pool_size: get_parse("DATABASE_POOL_SIZE", if is_prod { 20 } else { 5 }),

            redis_mode: get_or("REDIS_MODE", "standalone"),
            redis_url: get_or("REDIS_URL", "redis://localhost:6379/0"),
            redis_password: get("REDIS_PASSWORD"),
            redis_sentinels: get("REDIS_SENTINELS"),
            redis_sentinel_master: get("REDIS_SENTINEL_MASTER"),
            redis_sentinel_password: get("REDIS_SENTINEL_PASSWORD"),
            redis_cluster_nodes: get("REDIS_CLUSTER_NODES"),

            etcd_enabled: get_bool("ETCD_ENABLED", false),
            etcd_host: get_or("ETCD_HOST", "127.0.0.1"),
            etcd_port: get_parse("ETCD_PORT", 2379u16),
            etcd_protocol: get_or("ETCD_PROTOCOL", "http"),
            etcd_username: get("ETCD_USERNAME"),
            etcd_password: get("ETCD_PASSWORD"),
            etcd_timeout: get("ETCD_TIMEOUT").and_then(|v| v.parse().ok()),
            etcd_lease_ttl: get_parse("ETCD_LEASE_TTL", 10i64),

            cors_origins: parse_origins(vec![
                "http://localhost:3000".to_string(),
                "http://127.0.0.1:3000".to_string(),
            ]),
            server_host: get_or("SERVER_HOST", "0.0.0.0"),
            server_port: get_parse("SERVER_PORT", 7788u16),
            rate_limit_trusted_proxy_hops: get_parse("RATE_LIMIT_TRUSTED_PROXY_HOPS", 0usize),
            mock_auth_enabled: get_bool("MOCK_AUTH_ENABLED", !is_prod),

            log_file_name: get_or("LOG_FILE_NAME", "app.log"),
            log_level: get_or("LOG_LEVEL", "INFO"),
            log_file_size: get_parse("LOG_FILE_SIZE", 10u64 * 1024 * 1024),
            log_backup_count: get_parse("LOG_BACKUP_COUNT", 5usize),
        }
    }
}

impl Config {
    /// Sensible in-memory defaults for tests (no env, no files).
    #[doc(hidden)]
    pub fn test_default() -> Self {
        Config {
            jwt_secret: None,
            database_user: None,
            database_pass: None,
            database_host: "localhost".into(),
            database_port: 3306,
            database_name: None,
            database_charset: "utf8mb4".into(),
            database_pool_size: 5,
            redis_mode: "standalone".into(),
            redis_url: "redis://localhost:6379/0".into(),
            redis_password: None,
            redis_sentinels: None,
            redis_sentinel_master: None,
            redis_sentinel_password: None,
            redis_cluster_nodes: None,
            etcd_enabled: false,
            etcd_host: "127.0.0.1".into(),
            etcd_port: 2379,
            etcd_protocol: "http".into(),
            etcd_username: None,
            etcd_password: None,
            etcd_timeout: None,
            etcd_lease_ttl: 10,
            cors_origins: vec!["http://localhost:3000".into()],
            server_host: "0.0.0.0".into(),
            server_port: 7788,
            rate_limit_trusted_proxy_hops: 0,
            mock_auth_enabled: true,
            log_file_name: "app.log".into(),
            log_level: "INFO".into(),
            log_file_size: 10 * 1024 * 1024,
            log_backup_count: 5,
        }
    }
}
