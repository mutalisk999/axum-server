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

    /// Start a CPU-bound background task on tokio's blocking thread pool
    /// (`spawn_blocking`), keeping it off the async worker threads that serve
    /// HTTP requests and IO tasks. Use this instead of `start` for work that
    /// computes without `.await`-ing; running such work via `start` would pin
    /// an async worker and degrade request latency.
    ///
    /// The closure is synchronous and receives a `CancellationToken`. Because a
    /// blocking task CANNOT be preempted or force-cancelled, it must poll
    /// `token.is_cancelled()` at checkpoints and return promptly; otherwise
    /// `stop`/`stop_all` will block until it finishes on its own.
    pub async fn start_blocking<F>(&self, id: &str, name: &str, f: F) -> bool
    where
        F: FnOnce(CancellationToken) + Send + 'static,
    {
        let mut map = self.inner.lock().await;
        if map.contains_key(id) {
            tracing::warn!("Task with ID {id} already exists");
            return false;
        }
        let token = self.root.child_token();
        let child = token.clone();
        let handle = tokio::task::spawn_blocking(move || {
            f(child);
        });
        map.insert(
            id.to_string(),
            TaskEntry {
                handle,
                token,
                name: name.to_string(),
            },
        );
        tracing::info!("Started blocking task: {name} (ID: {id})");
        true
    }

    pub async fn stop(&self, id: &str) -> bool {
        // Remove under the lock, then release it before awaiting the handle.
        // Holding the lock across `.await` would block every concurrent
        // start/stop until the task reaches its next cancellation checkpoint —
        // which, for a `start_blocking` task, can be a long compute chunk.
        // `stop_all` already does this; keep the two symmetric.
        let entry = {
            let mut map = self.inner.lock().await;
            map.remove(id)
        };
        if let Some(entry) = entry {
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

/// Sample CPU-bound task for `start_blocking`: a synchronous compute loop that
/// polls the token at every checkpoint so it stays promptly cancellable (a
/// blocking task cannot be force-stopped). Chunking the work and checking
/// `is_cancelled()` between chunks is the required pattern for cooperative
/// shutdown of blocking tasks.
pub fn sample_cpu_task(token: CancellationToken) {
    let mut acc: u64 = 0;
    while !token.is_cancelled() {
        // One chunk of CPU work between cancellation checks.
        for i in 0..5_000_000u64 {
            acc = acc.wrapping_add(i);
        }
        std::hint::black_box(acc);
    }
    tracing::info!("Sample CPU task stopped");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    /// A blocking CPU task that never `.await`s must NOT stall concurrent IO
    /// tasks: `spawn_blocking` keeps it off the async worker threads. We run a
    /// hot spin loop via `start_blocking` while an async ticker counts its
    /// ticks; if the ticker keeps ticking, IO work made progress despite the
    /// CPU hog.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blocking_task_does_not_stall_io_tasks() {
        let tm = TaskManager::new();

        // IO task: increment a counter every 10ms (pure await, no CPU).
        let ticks = Arc::new(AtomicU64::new(0));
        let ticks_c = ticks.clone();
        tm.start("ticker", "Ticker", move |token| async move {
            loop {
                tokio::select! {
                    _ = token.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {
                        ticks_c.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
        .await;

        // CPU task: a hot spin loop that never awaits.
        tm.start_blocking("cpu", "CPU hog", |token| {
            while !token.is_cancelled() {
                for i in 0..10_000_000u64 {
                    std::hint::black_box(i);
                }
            }
        })
        .await;

        // Let both run for ~300ms. If spawn_blocking isolation works, the
        // ticker should have fired roughly 300/10 = ~30 times. We assert a
        // conservative lower bound to stay robust on slow CI.
        let start = Instant::now();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let elapsed = start.elapsed();

        tm.stop_all().await;

        let n = ticks.load(Ordering::Relaxed);
        assert!(
            n >= 10,
            "ticker only advanced {n} times in {elapsed:?}; the blocking CPU \
             task appears to have stalled the async worker threads"
        );
    }

    /// `start_blocking` rejects a duplicate id, same as `start`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blocking_task_rejects_duplicate_id() {
        let tm = TaskManager::new();
        assert!(tm.start_blocking("dup", "First", |t| {
            while !t.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
        })
        .await);
        assert!(!tm.start_blocking("dup", "Second", |_| {}).await);
        tm.stop_all().await;
    }
}
