pub mod auth_controller;
pub mod user_controller;

use axum::{routing::get, Json, Router};
use serde_json::{json, Value};

use crate::app::SharedState;

async fn hello() -> Json<Value> {
    Json(json!({ "slogan": "Hello World!" }))
}

fn mock_router() -> Router<SharedState> {
    Router::new().route("/hello", get(hello))
}

/// Mirrors the Python layout: /api/mock/..., /api/users/..., /api/auth/...
/// (note the user routes are themselves under a /users path, so the full path
/// is /api/users/users/{id}).
pub fn api_router() -> Router<SharedState> {
    Router::new()
        .nest("/mock", mock_router())
        .nest("/users", user_controller::router())
        .nest("/auth", auth_controller::router())
}

/// Extract a bearer token from the Authorization header.
pub fn bearer_token(headers: &axum::http::HeaderMap) -> Option<String> {
    let h = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    h.strip_prefix("Bearer ")
        .or_else(|| h.strip_prefix("bearer "))
        .map(|s| s.to_string())
}
