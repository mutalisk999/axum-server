use serde_json::{json, Value};
use sqlx::MySqlPool;

use crate::app::SharedState;
use crate::errors::AppError;

/// Row shape pulled from the `users` table. created_at/updated_at are
/// formatted in SQL (DATE_FORMAT) to the exact "YYYY-MM-DD HH:MM:SS" string
/// the original scaffold returned, so no chrono mapping is needed here.
#[derive(sqlx::FromRow)]
struct UserRow {
    id: u64,
    username: String,
    email: String,
    created_at: String,
    updated_at: String,
}

const SELECT_COLS: &str = "id, username, email, \
    DATE_FORMAT(created_at, '%Y-%m-%d %H:%i:%s') AS created_at, \
    DATE_FORMAT(updated_at, '%Y-%m-%d %H:%i:%s') AS updated_at";

fn pool(state: &SharedState) -> Result<&MySqlPool, AppError> {
    // No DB configured -> the service is misconfigured (500), mirroring the
    // auth service's ensure_initialized path.
    state.db.as_ref().ok_or(AppError::ServiceConfig)
}

fn parse_id(user_id: &str) -> Result<u64, AppError> {
    user_id
        .parse::<u64>()
        .map_err(|_| AppError::NotFound("User not found".into()))
}

fn row_to_json(u: UserRow) -> Value {
    json!({
        "user_id": u.id.to_string(),
        "username": u.username,
        "email": u.email,
        "created_at": u.created_at,
        "updated_at": u.updated_at,
    })
}

/// MySQL SQLSTATE 23000 = integrity constraint violation (duplicate unique key).
fn is_duplicate(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23000"))
}

pub async fn get_user_info(state: &SharedState, user_id: &str) -> Result<Value, AppError> {
    let p = pool(state)?;
    let id = parse_id(user_id)?;
    let row = sqlx::query_as::<_, UserRow>(&format!(
        "SELECT {SELECT_COLS} FROM users WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(p)
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?;
    row.map(row_to_json)
        .ok_or_else(|| AppError::NotFound("User not found".into()))
}

pub async fn create_user(
    state: &SharedState,
    username: &str,
    email: &str,
) -> Result<Value, AppError> {
    let p = pool(state)?;
    let res = sqlx::query("INSERT INTO users (username, email) VALUES (?, ?)")
        .bind(username)
        .bind(email)
        .execute(p)
        .await;
    let id = match res {
        Ok(r) => r.last_insert_id(),
        Err(e) if is_duplicate(&e) => {
            return Err(AppError::BadRequest(
                "username or email already exists".into(),
            ))
        }
        Err(e) => return Err(AppError::Internal(e.to_string())),
    };
    let row = sqlx::query_as::<_, UserRow>(&format!(
        "SELECT {SELECT_COLS} FROM users WHERE id = ?"
    ))
    .bind(id)
    .fetch_one(p)
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(row_to_json(row))
}

pub async fn update_user(
    state: &SharedState,
    user_id: &str,
    username: Option<&str>,
    email: Option<&str>,
) -> Result<Value, AppError> {
    let p = pool(state)?;
    let id = parse_id(user_id)?;
    // COALESCE(?, col): a NULL bind (None) keeps the existing value, so only
    // the provided fields change.
    let res = sqlx::query(
        "UPDATE users SET username = COALESCE(?, username), \
         email = COALESCE(?, email) WHERE id = ?",
    )
    .bind(username)
    .bind(email)
    .bind(id)
    .execute(p)
    .await;
    if let Err(e) = &res {
        if is_duplicate(e) {
            return Err(AppError::BadRequest(
                "username or email already exists".into(),
            ));
        }
    }
    res.map_err(|e| AppError::Internal(e.to_string()))?;

    let row = sqlx::query_as::<_, UserRow>(&format!(
        "SELECT {SELECT_COLS} FROM users WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(p)
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?;
    row.map(row_to_json)
        .ok_or_else(|| AppError::NotFound("User not found".into()))
}

pub async fn delete_user(state: &SharedState, user_id: &str) -> Result<bool, AppError> {
    let p = pool(state)?;
    let id = parse_id(user_id)?;
    let res = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(p)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(res.rows_affected() > 0)
}
