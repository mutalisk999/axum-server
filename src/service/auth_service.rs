use serde_json::{json, Value};

use crate::app::SharedState;
use crate::errors::AppError;
use crate::utils::authentication::{Claims, DEFAULT_EXPIRATION_SEC};
use crate::utils::password_tools::verify_password;

/// Token lifetime returned to clients (7 days).
pub const TOKEN_EXPIRES_IN: i64 = DEFAULT_EXPIRATION_SEC;

/// DEV-ONLY mock credential (plaintext "admin123"). Only accepted while
/// mock_auth_enabled is true; production disables it.
const MOCK_ADMIN_PASSWORD_HASH: &str =
    "$2b$12$5yLWERchOfPdEQrZEiY93.F5NkYqLaVGaOu6D4umiWiBQW9rnx./a";

fn ensure_initialized(state: &SharedState) -> Result<(), AppError> {
    if state.auth.secret.is_none() {
        return Err(AppError::ServiceConfig);
    }
    Ok(())
}

pub async fn login(state: &SharedState, username: &str, password: &str) -> Result<Value, AppError> {
    ensure_initialized(state)?;

    if !state.config.mock_auth_enabled {
        // No real user store wired in -> service misconfigured (500), matching
        // the Python RuntimeError path.
        return Err(AppError::ServiceConfig);
    }

    // Always run bcrypt (even for unknown usernames) so response timing does
    // not reveal which usernames exist.
    let password_ok =
        verify_password(password.to_string(), MOCK_ADMIN_PASSWORD_HASH.to_string()).await;

    if username == "admin" && password_ok {
        let token = state
            .auth
            .generate_token("admin", TOKEN_EXPIRES_IN)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        return Ok(json!({
            "access_token": token,
            "token_type": "bearer",
            "expires_in": TOKEN_EXPIRES_IN,
        }));
    }
    Err(AppError::Unauthorized("Invalid username or password".into()))
}

/// Decode + blacklist check. Returns the claims, or None if invalid/expired/revoked.
pub async fn verify_token(state: &SharedState, token: &str) -> Option<Claims> {
    let payload = state.auth.decode_token(token)?;
    if state.redis.available()
        && state
            .redis
            .get(&format!("token_blacklist:{token}"))
            .await
            .is_some()
    {
        tracing::warn!("Token has been revoked");
        return None;
    }
    Some(payload)
}

pub async fn refresh_token(state: &SharedState, token: &str) -> Result<Value, AppError> {
    ensure_initialized(state)?;

    let payload = match verify_token(state, token).await {
        Some(p) => p,
        None => return Err(AppError::Unauthorized("Invalid token".into())),
    };

    let now = chrono::Utc::now().timestamp();
    let remaining = payload.exp - now;
    if remaining > 0 {
        revoke_token(state, token, remaining).await;
    }

    let new_token = state
        .auth
        .generate_token(&payload.sub, TOKEN_EXPIRES_IN)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(json!({
        "access_token": new_token,
        "token_type": "bearer",
        "expires_in": TOKEN_EXPIRES_IN,
    }))
}

pub async fn logout(state: &SharedState, token: &str) {
    if let Some(payload) = state.auth.decode_token(token) {
        let now = chrono::Utc::now().timestamp();
        let remaining = payload.exp - now;
        if remaining > 0 {
            revoke_token(state, token, remaining).await;
        }
    }
}

async fn revoke_token(state: &SharedState, token: &str, exp_seconds: i64) {
    if state.redis.available() {
        state
            .redis
            .set(&format!("token_blacklist:{token}"), "1", exp_seconds)
            .await;
    }
}
