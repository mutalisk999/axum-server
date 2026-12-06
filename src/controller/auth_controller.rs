use std::net::SocketAddr;

use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::Value;

use crate::app::SharedState;
use crate::controller::bearer_token;
use crate::errors::AppError;
use crate::schemas::{LoginRequest, RefreshTokenRequest};
use crate::service::auth_service;
use crate::utils::rate_limit::rate_limit;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/login", post(login))
        .route("/refresh", post(refresh))
        .route("/logout", post(logout))
}

async fn login(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(body): Json<LoginRequest>,
) -> Result<Json<Value>, AppError> {
    rate_limit(&state, &headers, Some(peer), "login", 5, 60).await?;
    if body.username.is_empty() || body.password.is_empty() {
        return Err(AppError::BadRequest("username and password are required".into()));
    }
    let info = auth_service::login(&state, &body.username, &body.password).await?;
    Ok(Json(info))
}

async fn refresh(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(body): Json<RefreshTokenRequest>,
) -> Result<Json<Value>, AppError> {
    rate_limit(&state, &headers, Some(peer), "refresh", 10, 60).await?;
    let info = auth_service::refresh_token(&state, &body.token).await?;
    Ok(Json(info))
}

async fn logout(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Result<Json<Value>, AppError> {
    rate_limit(&state, &headers, Some(peer), "logout", 10, 60).await?;
    let token = bearer_token(&headers)
        .ok_or_else(|| AppError::Unauthorized("Not authenticated".into()))?;
    auth_service::logout(&state, &token).await;
    Ok(Json(serde_json::json!({ "message": "Successfully logged out" })))
}
