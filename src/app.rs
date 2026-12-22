use axum::Router;
use tower_http::trace::TraceLayer;

use crate::{api, auth, state::AppState, ui};

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .merge(auth::routes::router())
        .merge(api::admin::router())
        .with_state(state)
        .merge(api::health::router())
        .merge(ui::router())
        .layer(TraceLayer::new_for_http())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use axum::{
        body::Body,
        http::{Request, StatusCode, header},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::build_router;
    use crate::{auth, config::db::Database, crypto::SecretBox, state::AppState};

    fn test_state() -> AppState {
        let db = Database::open_in_memory().unwrap();
        auth::bootstrap_admin_password(&db, "test-admin-pw").unwrap();
        let secrets = SecretBox::from_bytes(&[5u8; 32]);
        AppState::new(db, secrets, PathBuf::from("./data")).unwrap()
    }

    #[tokio::test]
    async fn health_returns_ok() {
        let app = build_router(test_state());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["service"], "ectovox");
    }

    #[tokio::test]
    async fn admin_root_serves_embedded_spa() {
        let app = build_router(test_state());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/admin/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains("Ectovox Settings"));
    }

    #[tokio::test]
    async fn admin_api_requires_auth_and_public_models_hides_secrets() {
        let state = test_state();
        let app = build_router(state.clone());

        // Unauthenticated request rejected.
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/admin/api/sources")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // Login succeeds and sets HttpOnly cookie.
        let login = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"password":"test-admin-pw"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::OK);
        let set_cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.contains("HttpOnly"));
        let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

        // Create model with API key.
        let create = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/api/models")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie_pair)
                    .body(Body::from(
                        r#"{
                            "display_name": "Llama 3.3 70B",
                            "model_id": "llama-3.3-70b-versatile",
                            "provider": "openai",
                            "base_url": "https://api.groq.com/openai/v1",
                            "api_key": "gsk-secret-never-leak",
                            "context_limit": 131072,
                            "enabled": true,
                            "is_default": true
                        }"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create.status(), StatusCode::CREATED);

        // Public GET /chat/models returns display name + context limit, zero secrets.
        let public = app
            .oneshot(
                Request::builder()
                    .uri("/chat/models")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(public.status(), StatusCode::OK);
        let raw = public.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8(raw.to_vec()).unwrap();
        assert!(!text.contains("gsk-secret-never-leak"));
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["default"], "llama-3-3-70b");
        assert_eq!(json["models"][0]["display_name"], "Llama 3.3 70B");
        assert_eq!(json["models"][0]["context_limit"], 131072);
    }
}
