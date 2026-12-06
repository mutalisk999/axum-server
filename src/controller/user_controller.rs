use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::app::SharedState;
use crate::controller::bearer_token;
use crate::errors::AppError;
use crate::schemas::{validate_email, CreateUserRequest, UpdateUserRequest};
use crate::service::{auth_service, user_service};

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/users", post(create_user))
        .route(
            "/users/:user_id",
            get(get_user).put(update_user).delete(delete_user),
        )
}

/// Auth guard: 401 if no/invalid bearer token (mirrors get_current_user).
async fn require_auth(state: &SharedState, headers: &HeaderMap) -> Result<(), AppError> {
    let token = bearer_token(headers)
        .ok_or_else(|| AppError::Unauthorized("Not authenticated".into()))?;
    auth_service::verify_token(state, &token)
        .await
        .ok_or_else(|| AppError::Unauthorized("Invalid or expired token".into()))?;
    Ok(())
}

async fn get_user(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<Json<Value>, AppError> {
    require_auth(&state, &headers).await?;
    let v = user_service::get_user_info(&state, &user_id).await?;
    Ok(Json(v))
}

async fn create_user(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<CreateUserRequest>,
) -> Result<Json<Value>, AppError> {
    require_auth(&state, &headers).await?;
    if body.username.is_empty() || !validate_email(&body.email) {
        return Err(AppError::BadRequest("Invalid username or email".into()));
    }
    let v = user_service::create_user(&state, &body.username, &body.email).await?;
    Ok(Json(v))
}

async fn update_user(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<UpdateUserRequest>,
) -> Result<Json<Value>, AppError> {
    require_auth(&state, &headers).await?;
    if body.username.is_none() && body.email.is_none() {
        return Err(AppError::BadRequest("No fields to update".into()));
    }
    if let Some(email) = &body.email {
        if !validate_email(email) {
            return Err(AppError::BadRequest("Invalid email address".into()));
        }
    }
    let v = user_service::update_user(
        &state,
        &user_id,
        body.username.as_deref(),
        body.email.as_deref(),
    )
    .await?;
    Ok(Json(v))
}

async fn delete_user(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<Json<Value>, AppError> {
    require_auth(&state, &headers).await?;
    let ok = user_service::delete_user(&state, &user_id).await?;
    Ok(Json(json!({ "success": ok })))
}
