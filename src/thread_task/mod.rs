use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

struct TaskEntry {
    handle: JoinHandle<()>,
    token: CancellationToken,
    name: String,
}

/// Equivalent of the Python ThreadManager / NamedThread: named background
/// tasks, each with its own cancellation token (a child of a root token so
/// `stop_all` cancels everything, like Application.global_stop).
#[derive(Clone)]
pub struct TaskManager {
    inner: Arc<Mutex<HashMap<String, TaskEntry>>>,
    root: CancellationToken,
}

impl Default for TaskManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            root: CancellationToken::new(),
        }
    }

    pub async fn start<F, Fut>(&self, id: &str, name: &str, f: F) -> bool
    where
        F: FnOnce(CancellationToken) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut map = self.inner.lock().await;
        if map.contains_key(id) {
            tracing::warn!("Task with ID {id} already exists");
            return false;
        }
        let token = self.root.child_token();
        let child = token.clone();
        let handle = tokio::spawn(async move {
            f(child).await;
        });
        map.insert(
            id.to_string(),
            TaskEntry {
                handle,
                token,
                name: name.to_string(),
            },
        );
        tracing::info!("Started task: {name} (ID: {id})");
        true
    }

    pub async fn stop(&self, id: &str) -> bool {
        let mut map = self.inner.lock().await;
        if let Some(entry) = map.remove(id) {
            tracing::info!("Stopping task: {} (ID: {id})", entry.name);
            entry.token.cancel();
            let _ = entry.handle.await;
            tracing::info!("Task {id} stopped");
            true
        } else {
            tracing::warn!("Task with ID {id} does not exist");
            false
        }
    }

    pub async fn stop_all(&self) {
        tracing::info!("Stopping all tasks");
        self.root.cancel();
        let mut map = self.inner.lock().await;
        let entries: Vec<(String, TaskEntry)> = map.drain().collect();
        drop(map);
        for (id, entry) in entries {
            let _ = entry.handle.await;
            tracing::info!("Task {id} stopped");
        }
        tracing::info!("All tasks stopped");
    }
}

/// Sample background task: logs once a second until cancelled.
pub async fn sample_task(token: CancellationToken) {
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                tracing::info!("Sample task running...");
            }
        }
    }
    tracing::info!("Sample task stopped");
}
