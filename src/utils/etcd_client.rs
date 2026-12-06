use std::sync::Arc;
use std::time::Duration;

use etcd_client::{Client, ConnectOptions, PutOptions};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Minimal async etcd wrapper: register (lease+put), keep-alive (background
/// task), publish (unique lease-bound key), close. Mirrors the opt-in Python
/// EtcdClient; unverified against a live etcd.
#[derive(Clone)]
pub struct EtcdClient {
    client: Arc<Mutex<Client>>,
    default_ttl: i64,
}

impl EtcdClient {
    pub async fn connect(
        host: &str,
        port: u16,
        username: Option<String>,
        password: Option<String>,
        default_ttl: i64,
    ) -> anyhow::Result<Self> {
        let endpoint = format!("{host}:{port}");
        let mut opts = ConnectOptions::new();
        if let (Some(u), Some(p)) = (username, password) {
            opts = opts.with_user(u, p);
        }
        let client = Client::connect([endpoint], Some(opts)).await?;
        Ok(Self {
            client: Arc::new(Mutex::new(client)),
            default_ttl,
        })
    }

    /// Grant a lease and put a lease-bound key. Returns the lease id.
    pub async fn register(&self, key: &str, value: &str, ttl: Option<i64>) -> anyhow::Result<i64> {
        let ttl = ttl.unwrap_or(self.default_ttl);
        let mut c = self.client.lock().await;
        let lease = c.lease_grant(ttl, None).await?;
        let id = lease.id();
        c.put(key, value, Some(PutOptions::new().with_lease(id))).await?;
        tracing::info!("Etcd registered key={key} ttl={ttl} lease={id}");
        Ok(id)
    }

    /// Write a unique lease-bound key under `topic` (etcd has no native pub/sub).
    pub async fn publish(&self, topic: &str, value: &str, ttl: Option<i64>) -> anyhow::Result<String> {
        let ttl = ttl.unwrap_or(self.default_ttl);
        let key = format!("{}/{}", topic.trim_end_matches('/'), Uuid::new_v4().simple());
        let mut c = self.client.lock().await;
        let lease = c.lease_grant(ttl, None).await?;
        c.put(key.clone(), value, Some(PutOptions::new().with_lease(lease.id())))
            .await?;
        Ok(key)
    }

    /// Refresh `lease_id` every `interval` seconds on a background task until
    /// the token is cancelled (equivalent to the keepalive NamedThread).
    pub fn keep_alive(&self, lease_id: i64, interval: u64, token: CancellationToken) {
        let client = self.client.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = token.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(interval)) => {
                        let mut c = client.lock().await;
                        match c.lease_keep_alive(lease_id).await {
                            Ok((mut keeper, _stream)) => {
                                if let Err(e) = keeper.keep_alive().await {
                                    tracing::error!("Etcd lease keepalive refresh failed: {e}");
                                }
                            }
                            Err(e) => tracing::error!("Etcd lease keepalive failed: {e}"),
                        }
                    }
                }
            }
            tracing::info!("Etcd keepalive for lease {lease_id} stopped");
        });
    }
}
