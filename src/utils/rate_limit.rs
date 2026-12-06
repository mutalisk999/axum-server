use std::net::SocketAddr;
use std::time::Instant;

use axum::http::HeaderMap;

use crate::app::SharedState;
use crate::errors::AppError;

/// Cap on distinct in-memory rate-limit buckets, matching the Python
/// `_MEMORY_STORE_MAX_KEYS`. Prevents unbounded memory growth while Redis is
/// unavailable (every distinct `rate_limit:{func}:{ip}` would otherwise become
/// a permanent entry — an attacker-leverageable DoS during a Redis outage).
const MEMORY_STORE_MAX_KEYS: usize = 10_000;

/// Best-effort client IP used as the rate-limit bucket key. With 0 trusted
/// hops only the transport peer is trusted (X-Forwarded-For is forgeable);
/// with N hops the real client is the Nth entry from the right of XFF.
pub fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>, trusted_proxy_hops: usize) -> String {
    if trusted_proxy_hops > 0 {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            let parts: Vec<&str> = xff
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                let idx = parts.len().saturating_sub(trusted_proxy_hops);
                return parts[idx].to_string();
            }
        }
    }
    peer.map(|p| p.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Fixed-window via Redis (Lua), sliding-window in-memory fallback. Returns
/// Err(TooManyRequests) when the limit is exceeded.
pub async fn rate_limit(
    state: &SharedState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    func: &str,
    max_requests: usize,
    window_seconds: i64,
) -> Result<(), AppError> {
    let ip = client_ip(headers, peer, state.config.rate_limit_trusted_proxy_hops);
    let key = format!("rate_limit:{func}:{ip}");

    if state.redis.available() {
        match state.redis.incr_with_expire(&key, window_seconds).await {
            Ok(count) => {
                if count > max_requests as i64 {
                    tracing::warn!("Rate limit exceeded for {ip} on {func}");
                    return Err(AppError::TooManyRequests(
                        "Too many requests. Please try again later.".into(),
                    ));
                }
                return Ok(());
            }
            Err(e) => {
                tracing::warn!(
                    "Rate limit Redis backend unavailable, falling back to in-memory ({e})"
                );
            }
        }
    }

    // In-memory sliding window.
    let now = Instant::now();
    let window = window_seconds as f64;
    // Recover from a poisoned mutex instead of panicking: a handler could have
    // panicked while holding the lock, but the stored timestamps are still
    // valid, so the limiter should keep working.
    let mut store = state.rate_store.lock().unwrap_or_else(|e| e.into_inner());
    let bucket = store.entry(key).or_default();
    bucket.retain(|t| now.duration_since(*t).as_secs_f64() < window);
    if bucket.len() >= max_requests {
        tracing::warn!("Rate limit exceeded for {ip} on {func}");
        return Err(AppError::TooManyRequests(
            "Too many requests. Please try again later.".into(),
        ));
    }
    bucket.push(now);

    // Periodically purge expired timestamps and drop emptied buckets so the
    // store cannot grow without bound (ported from the Python sweep).
    if store.len() > MEMORY_STORE_MAX_KEYS {
        store.retain(|_, v| {
            v.retain(|t| now.duration_since(*t).as_secs_f64() < window);
            !v.is_empty()
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    fn xff() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.1.1.1, 2.2.2.2, 3.3.3.3"),
        );
        h
    }

    #[test]
    fn zero_hops_ignores_xff() {
        assert_eq!(client_ip(&xff(), None, 0), "unknown");
    }

    #[test]
    fn one_hop_takes_rightmost() {
        assert_eq!(client_ip(&xff(), None, 1), "3.3.3.3");
    }

    #[test]
    fn two_hops_takes_second_from_right() {
        assert_eq!(client_ip(&xff(), None, 2), "2.2.2.2");
    }

    #[test]
    fn more_hops_than_entries_clamps_left() {
        assert_eq!(client_ip(&xff(), None, 9), "1.1.1.1");
    }
}