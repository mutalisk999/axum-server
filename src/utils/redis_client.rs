use std::sync::{Arc, OnceLock};

use redis::aio::{ConnectionManager, MultiplexedConnection};
use redis::cluster_async::ClusterConnection;
use redis::sentinel::SentinelClient;
use tokio::sync::Mutex;

use crate::config::Config;

/// Atomic INCR + EXPIRE-on-first, so a rate-limit key can never outlive its
/// window (identical to the Python Lua script). In cluster mode the single-key
/// script runs on the key's slot node.
const INCR_EXPIRE_SCRIPT: &str = r#"
local count = redis.call('INCR', KEYS[1])
if count == 1 then
    redis.call('EXPIRE', KEYS[1], ARGV[1])
end
return count
"#;

/// The rate-limit Lua script, compiled once and reused across calls.
fn limit_script() -> &'static redis::Script {
    static SCRIPT: OnceLock<redis::Script> = OnceLock::new();
    SCRIPT.get_or_init(|| redis::Script::new(INCR_EXPIRE_SCRIPT))
}

/// Sentinel client plus a cached master connection. The master is resolved
/// through the sentinels only when the cache is empty (first use or after an
/// error invalidated it), avoiding a sentinel round trip on every operation.
struct SentinelState {
    client: SentinelClient,
    conn: Option<MultiplexedConnection>,
}

/// Three client topologies, all async and all Clone (cheap handle clones).
//
// The variants differ in size (ConnectionManager is the largest), but each is
// cloned on every op and dispatched on the hot path; boxing the large variant
// to equalize sizes would add an allocation + indirection per request for no
// real gain, since there is exactly one long-lived Backend per process.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
enum Backend {
    Standalone(ConnectionManager),
    Cluster(ClusterConnection),
    Sentinel(Arc<Mutex<SentinelState>>),
}

/// Async Redis wrapper. Construction never fails hard: a down backend logs and
/// degrades (reads return None; `incr_with_expire` errors so the rate limiter
/// falls back to its in-memory window).
#[derive(Clone)]
pub struct RedisClient {
    backend: Option<Backend>,
    pub mode: String,
}

/// Parse "host:port,host:port" into redis:// URLs, embedding `password` as the
/// URL auth when provided.
fn parse_nodes(spec: &Option<String>, password: &Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(s) = spec {
        for item in s.split(',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let (host, port) = match item.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.to_string()),
                None => (item.to_string(), "6379".to_string()),
            };
            let url = match password {
                Some(pw) if !pw.is_empty() => format!("redis://:{pw}@{host}:{port}"),
                _ => format!("redis://{host}:{port}"),
            };
            out.push(url);
        }
    }
    out
}

impl RedisClient {
    pub async fn new(cfg: &Config) -> Self {
        let mode = cfg.redis_mode.to_lowercase();
        match Self::connect(cfg, &mode).await {
            Ok(b) => {
                tracing::info!("Redis connection established successfully (mode={mode})");
                Self {
                    backend: Some(b),
                    mode,
                }
            }
            Err(e) => {
                tracing::warn!(
                    "Redis {mode} not available at startup: {e}. Operations will degrade."
                );
                Self {
                    backend: None,
                    mode,
                }
            }
        }
    }

    async fn connect(cfg: &Config, mode: &str) -> redis::RedisResult<Backend> {
        match mode {
            "cluster" => {
                let nodes = parse_nodes(&cfg.redis_cluster_nodes, &None);
                let mut builder = redis::cluster::ClusterClient::builder(nodes);
                if let Some(pw) = &cfg.redis_password {
                    if !pw.is_empty() {
                        builder = builder.password(pw.clone());
                    }
                }
                let client = builder.build()?;
                let conn = client.get_async_connection().await?;
                Ok(Backend::Cluster(conn))
            }
            "sentinel" => {
                // sentinel_password authenticates to the sentinels (URL auth);
                // password authenticates to the resolved data master (node info).
                let params = parse_nodes(&cfg.redis_sentinels, &cfg.redis_sentinel_password);
                let node_info = redis::sentinel::SentinelNodeConnectionInfo {
                    tls_mode: None,
                    redis_connection_info: cfg.redis_password.as_ref().and_then(|pw| {
                        if pw.is_empty() {
                            None
                        } else {
                            Some(redis::RedisConnectionInfo {
                                password: Some(pw.clone()),
                                ..Default::default()
                            })
                        }
                    }),
                };
                let mut client = SentinelClient::build(
                    params,
                    cfg.redis_sentinel_master.clone().unwrap_or_default(),
                    Some(node_info),
                    redis::sentinel::SentinelServerType::Master,
                )?;
                // Probe + prime the cache so a fully-down sentinel set degrades
                // at startup.
                let conn = client.get_async_connection().await?;
                Ok(Backend::Sentinel(Arc::new(Mutex::new(SentinelState {
                    client,
                    conn: Some(conn),
                }))))
            }
            _ => {
                let client = redis::Client::open(cfg.redis_url.clone())?;
                let cm = ConnectionManager::new(client).await?;
                Ok(Backend::Standalone(cm))
            }
        }
    }

    /// A client with no backend (used by tests). All ops degrade.
    pub fn disabled() -> Self {
        Self {
            backend: None,
            mode: "standalone".to_string(),
        }
    }

    pub fn available(&self) -> bool {
        self.backend.is_some()
    }

    /// Fetch a master connection, using the cached one when present.
    async fn sentinel_conn(
        st: &Arc<Mutex<SentinelState>>,
    ) -> redis::RedisResult<MultiplexedConnection> {
        let mut g = st.lock().await;
        if let Some(c) = &g.conn {
            return Ok(c.clone());
        }
        let c = g.client.get_async_connection().await?;
        g.conn = Some(c.clone());
        Ok(c)
    }

    /// Drop the cached master connection so the next op re-resolves it through
    /// the sentinels (handles master failover after an error).
    async fn sentinel_invalidate(st: &Arc<Mutex<SentinelState>>) {
        st.lock().await.conn = None;
    }

    pub async fn get(&self, key: &str) -> Option<String> {
        let backend = self.backend.clone()?;
        let res: redis::RedisResult<Option<String>> = match backend {
            Backend::Standalone(mut c) => redis_get(&mut c, key).await,
            Backend::Cluster(mut c) => redis_get(&mut c, key).await,
            Backend::Sentinel(st) => match Self::sentinel_conn(&st).await {
                Ok(mut c) => {
                    let r = redis_get(&mut c, key).await;
                    if r.is_err() {
                        Self::sentinel_invalidate(&st).await;
                    }
                    r
                }
                Err(e) => Err(e),
            },
        };
        match res {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("Redis get error: {e}");
                None
            }
        }
    }

    pub async fn set(&self, key: &str, value: &str, expire: i64) -> bool {
        let backend = match self.backend.clone() {
            Some(b) => b,
            None => return false,
        };
        let res: redis::RedisResult<()> = match backend {
            Backend::Standalone(mut c) => redis_set(&mut c, key, value, expire).await,
            Backend::Cluster(mut c) => redis_set(&mut c, key, value, expire).await,
            Backend::Sentinel(st) => match Self::sentinel_conn(&st).await {
                Ok(mut c) => {
                    let r = redis_set(&mut c, key, value, expire).await;
                    if r.is_err() {
                        Self::sentinel_invalidate(&st).await;
                    }
                    r
                }
                Err(e) => Err(e),
            },
        };
        match res {
            Ok(_) => true,
            Err(e) => {
                tracing::error!("Redis set error: {e}");
                false
            }
        }
    }

    pub async fn delete(&self, key: &str) -> bool {
        let backend = match self.backend.clone() {
            Some(b) => b,
            None => return false,
        };
        let res: redis::RedisResult<()> = match backend {
            Backend::Standalone(mut c) => redis_del(&mut c, key).await,
            Backend::Cluster(mut c) => redis_del(&mut c, key).await,
            Backend::Sentinel(st) => match Self::sentinel_conn(&st).await {
                Ok(mut c) => {
                    let r = redis_del(&mut c, key).await;
                    if r.is_err() {
                        Self::sentinel_invalidate(&st).await;
                    }
                    r
                }
                Err(e) => Err(e),
            },
        };
        match res {
            Ok(_) => true,
            Err(e) => {
                tracing::error!("Redis delete error: {e}");
                false
            }
        }
    }

    /// Atomic INCR + first-hit EXPIRE via Lua. Errors on Redis failure so the
    /// caller (rate limiter) can fall back to its in-memory limiter.
    pub async fn incr_with_expire(&self, key: &str, expire_seconds: i64) -> anyhow::Result<i64> {
        let backend = self
            .backend
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Redis client is not initialized"))?;
        let count: i64 = match backend {
            Backend::Standalone(mut c) => {
                limit_script().key(key).arg(expire_seconds).invoke_async(&mut c).await?
            }
            Backend::Cluster(mut c) => {
                limit_script().key(key).arg(expire_seconds).invoke_async(&mut c).await?
            }
            Backend::Sentinel(st) => {
                let mut c = Self::sentinel_conn(&st).await?;
                match limit_script().key(key).arg(expire_seconds).invoke_async(&mut c).await {
                    Ok(v) => v,
                    Err(e) => {
                        Self::sentinel_invalidate(&st).await;
                        return Err(e.into());
                    }
                }
            }
        };
        Ok(count)
    }
}

// Low-level command helpers, generic over any async connection so the three
// backends share one implementation.
async fn redis_get<C: redis::aio::ConnectionLike + Send>(
    conn: &mut C,
    key: &str,
) -> redis::RedisResult<Option<String>> {
    redis::cmd("GET").arg(key).query_async(conn).await
}

async fn redis_set<C: redis::aio::ConnectionLike + Send>(
    conn: &mut C,
    key: &str,
    value: &str,
    expire: i64,
) -> redis::RedisResult<()> {
    if expire > 0 {
        redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("EX")
            .arg(expire)
            .query_async(conn)
            .await
    } else {
        redis::cmd("SET").arg(key).arg(value).query_async(conn).await
    }
}

async fn redis_del<C: redis::aio::ConnectionLike + Send>(
    conn: &mut C,
    key: &str,
) -> redis::RedisResult<()> {
    redis::cmd("DEL").arg(key).query_async(conn).await
}