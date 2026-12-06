use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use std::net::SocketAddr;
use tower::ServiceExt; // for `oneshot`

use axum_server::app;

const SECRET: &str = "integration-test-secret-key-32bytes!!";

#[tokio::test]
async fn hello_ok() {
    let router = app::build_router(app::test_state(SECRET));
    let resp = router
        .oneshot(
            Request::builder()
                .uri("/api/mock/hello")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn users_requires_auth() {
    let router = app::build_router(app::test_state(SECRET));
    let resp = router
        .oneshot(
            Request::builder()
                .uri("/api/users/users/1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_mock_admin_returns_token() {
    let router = app::build_router(app::test_state(SECRET));
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"username":"admin","password":"admin123"}"#))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo("127.0.0.1:12345".parse::<SocketAddr>().unwrap()));

    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024)
        .await
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["token_type"], "bearer");
    assert!(v["access_token"].is_string());
}

#[tokio::test]
async fn login_bad_credentials_401() {
    let router = app::build_router(app::test_state(SECRET));
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo("127.0.0.1:12346".parse::<SocketAddr>().unwrap()));

    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}
