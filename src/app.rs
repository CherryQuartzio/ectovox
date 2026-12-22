use std::sync::Arc;

use axum::{
    Router,
    http::{HeaderValue, Method, header},
};
use tower_governor::{
    GovernorLayer, governor::GovernorConfigBuilder, key_extractor::SmartIpKeyExtractor,
};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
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

    let per_min = state.current_config().access.rate_limit_per_min.max(1);
    let governor_conf = Arc::new(
        GovernorConfigBuilder::default()
            .key_extractor(SmartIpKeyExtractor)
            .per_second((60 / per_min.min(60)).max(1).into())
            .burst_size(per_min)
            .finish()
            .expect("valid rate limiter configuration"),
    );

    let chat_routes = api::chat::router()
        .layer(GovernorLayer::new(governor_conf))
        .layer(cors);

    Router::new()
        .merge(chat_routes)
        .merge(auth::routes::router())
        .merge(api::admin::router())
        .merge(api::health::router())
        .with_state(state)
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
        let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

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
