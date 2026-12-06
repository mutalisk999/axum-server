//! DB-backed integration test for the real sqlx user_service queries.
//!
//! Skipped unless `TEST_DATABASE_URL` is set (so the default `cargo test` stays
//! infra-free). CI sets it to a MySQL service container. Example:
//!   TEST_DATABASE_URL=mysql://root:rootpass@127.0.0.1:3306/test_db cargo test --test user_db
use axum_server::service::user_service;

const SECRET: &str = "ci-db-test-secret-key-at-least-32by";

#[tokio::test]
async fn user_crud_roundtrip() {
    let url = match std::env::var("TEST_DATABASE_URL") {
        Ok(u) if !u.is_empty() => u,
        _ => {
            eprintln!("skipping user_crud_roundtrip: TEST_DATABASE_URL not set");
            return;
        }
    };

    let pool = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("connect to TEST_DATABASE_URL");

    axum_server::database::run_migrations(&pool)
        .await
        .expect("run migrations");
    sqlx::query("DELETE FROM users")
        .execute(&pool)
        .await
        .expect("clean users table");

    let state = axum_server::app::test_state_with_db(SECRET, pool);

    // create
    let created = user_service::create_user(&state, "alice", "alice@example.com")
        .await
        .expect("create ok");
    assert_eq!(created["username"], "alice");
    let id = created["user_id"].as_str().unwrap().to_string();

    // get
    let got = user_service::get_user_info(&state, &id).await.expect("get ok");
    assert_eq!(got["email"], "alice@example.com");

    // update only the email; COALESCE keeps username
    let updated = user_service::update_user(&state, &id, None, Some("new@example.com"))
        .await
        .expect("update ok");
    assert_eq!(updated["email"], "new@example.com");
    assert_eq!(updated["username"], "alice");

    // duplicate email -> BadRequest
    assert!(user_service::create_user(&state, "bob", "new@example.com")
        .await
        .is_err());

    // non-existent id -> NotFound
    assert!(user_service::get_user_info(&state, "999999").await.is_err());

    // delete, then it's gone
    assert!(user_service::delete_user(&state, &id).await.expect("delete ok"));
    assert!(user_service::get_user_info(&state, &id).await.is_err());
}