use std::sync::Arc;

use axum::{
    Router,
    http::{HeaderValue, Method, header},
};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};

use crate::{api, auth, state::AppState, ui};

pub fn build_router(state: AppState) -> Router {
    let config_handle = Arc::clone(&state.config);
    let cors = CorsLayer::new()
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .allow_origin(AllowOrigin::predicate(move |origin: &HeaderValue, _| {
            let Ok(origin_str) = origin.to_str() else {
                return false;
            };
            let allowed = &config_handle.load().access.allowed_origins;
            if allowed.is_empty() {
                return false;
            }
            allowed
                .iter()
                .any(|o| o == "*" || o.trim_end_matches('/') == origin_str.trim_end_matches('/'))
        }));

    // Both `POST /chat` and `GET /chat/models` are cross-origin public API routes.
    let public_chat_routes = api::chat::router()
        .merge(api::admin::public_router())
        .layer(cors);

    Router::new()
        .merge(public_chat_routes)
        .merge(auth::routes::router())
        .merge(api::admin::router())
        .merge(api::health::router())
        .with_state(state)
        .merge(ui::router())
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        ))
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
        assert_eq!(
            response.headers().get(header::X_FRAME_OPTIONS).unwrap(),
            "DENY"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains("Ectovox Settings"));
    }

    #[tokio::test]
    async fn admin_api_requires_auth_and_public_models_is_cors_and_solorium_compatible() {
        let state = test_state();
        let app = build_router(state);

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
        assert!(set_cookie.contains("Secure"));
        let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

        // Allow an origin so we can assert CORS headers on `/chat/models`.
        let access = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/admin/api/settings/access")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie_pair)
                    .body(Body::from(
                        r#"{"allowed_origins":["https://blog.example.com"]}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(access.status(), StatusCode::OK);

        let payload = r#"{
            "display_name": "Llama 3.3 70B",
            "model_id": "llama-3.3-70b-versatile",
            "provider": "openai",
            "base_url": "https://api.groq.com/openai/v1",
            "api_key": "gsk-secret-never-leak",
            "context_limit": 131072,
            "enabled": true,
            "is_default": true
        }"#;
        let create = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/api/models")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie_pair)
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create.status(), StatusCode::CREATED);

        // Duplicate slug creation must return 409 Conflict instead of overwriting.
        let dup = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/api/models")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie_pair)
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dup.status(), StatusCode::CONFLICT);

        let public = app
            .oneshot(
                Request::builder()
                    .uri("/chat/models")
                    .header(header::ORIGIN, "https://blog.example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(public.status(), StatusCode::OK);
        assert_eq!(
            public
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "https://blog.example.com"
        );
        let raw = public.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8(raw.to_vec()).unwrap();
        assert!(!text.contains("gsk-secret-never-leak"));
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["default"], "llama-3-3-70b");
        assert_eq!(json["models"][0], "llama-3-3-70b");
        assert_eq!(json["model_details"][0]["display_name"], "Llama 3.3 70B");
        assert_eq!(json["model_details"][0]["context_limit"], 131072);
    }

    #[tokio::test]
    async fn webhook_refresh_rejects_missing_or_wrong_secret() {
        let app = build_router(test_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/refresh?secret=nope")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
}
