use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{ConnectInfo, FromRequestParts, State},
    http::{Extensions, HeaderMap, StatusCode, request::Parts},
    response::IntoResponse,
    routing::{get, post},
};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::Duration;

use crate::auth::{
    SESSION_COOKIE_NAME, create_session, delete_session, update_admin_password, validate_session,
    verify_admin_password,
};
use crate::error::AppError;
use crate::rate_limit::resolve_client_ip;
use crate::state::AppState;

/// Extractor guaranteeing the request carries a valid admin session cookie.
pub struct RequireAdmin;

impl FromRequestParts<AppState> for RequireAdmin {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_request_parts(parts, state)
            .await
            .map_err(|_| AppError::Unauthorized)?;
        let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
            return Err(AppError::Unauthorized);
        };
        if validate_session(&state.db, cookie.value())? {
            Ok(RequireAdmin)
        } else {
            Err(AppError::Unauthorized)
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Serialize)]
pub struct AuthStatusResponse {
    pub authenticated: bool,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/api/login", post(login))
        .route("/admin/api/logout", post(logout))
        .route("/admin/api/me", get(me))
        .route("/admin/api/password", post(change_password))
}

async fn login(
    State(state): State<AppState>,
    extensions: Extensions,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<LoginRequest>,
) -> Result<axum::response::Response, AppError> {
    let cfg = state.current_config();
    let peer_ip = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let client_ip = resolve_client_ip(peer_ip, &headers, &cfg.access.trusted_proxies);

    // Count only failed attempts with a short 15-minute cooldown (avoids 24h proxy lockouts).
    if let Err(retry_after) = state.login_limiter.check_failures(client_ip, 5, 15) {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", retry_after.to_string())],
            Json(json!({ "error": "Too many failed login attempts. Please wait and try again." })),
        )
            .into_response());
    }

    // Bound the Argon2id queue immediately so bursts cannot stall legitimate admin logins.
    let Ok(permit) = Arc::clone(&state.auth_semaphore).try_acquire_owned() else {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", "2".to_string())],
            Json(json!({ "error": "Login service is busy. Please try again in a moment." })),
        )
            .into_response());
    };
    // Re-check failure limit after acquiring the slot so concurrent bursts cannot bypass it.
    if let Err(retry_after) = state.login_limiter.check_failures(client_ip, 5, 15) {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", retry_after.to_string())],
            Json(json!({ "error": "Too many failed login attempts. Please wait and try again." })),
        )
            .into_response());
    }
    let db = state.db.clone();
    let candidate = body.password;
    let valid = tokio::task::spawn_blocking(move || {
        let _keep = permit;
        verify_admin_password(&db, &candidate)
    })
    .await
    .map_err(|e| AppError::Internal(format!("password verify panicked: {e}")))??;

    if !valid {
        state.login_limiter.record_failure(client_ip);
        return Err(AppError::Unauthorized);
    }

    state.login_limiter.clear_failures(client_ip);
    let ttl_days = cfg.access.session_ttl_days.clamp(1, 365);
    let token = create_session(&state.db, ttl_days)?;

    let cookie = Cookie::build((SESSION_COOKIE_NAME, token))
        .http_only(true)
        .secure(state.cookie_secure)
        .same_site(SameSite::Lax)
        .path("/admin")
        .max_age(Duration::days(i64::from(ttl_days)))
        .build();

    Ok((
        jar.add(cookie),
        Json(AuthStatusResponse {
            authenticated: true,
        }),
    )
        .into_response())
}

async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), AppError> {
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        delete_session(&state.db, cookie.value())?;
    }
    let removal = Cookie::build((SESSION_COOKIE_NAME, ""))
        .http_only(true)
        .secure(state.cookie_secure)
        .same_site(SameSite::Lax)
        .path("/admin")
        .max_age(Duration::ZERO)
        .build();
    Ok((jar.add(removal), StatusCode::NO_CONTENT))
}

async fn me(_admin: RequireAdmin) -> Json<AuthStatusResponse> {
    Json(AuthStatusResponse {
        authenticated: true,
    })
}

async fn change_password(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    jar: CookieJar,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<(CookieJar, StatusCode), AppError> {
    let permit = Arc::clone(&state.auth_semaphore)
        .acquire_owned()
        .await
        .map_err(|_| AppError::Internal("auth semaphore closed".into()))?;
    let db = state.db.clone();
    let cur = body.current_password;
    let next = body.new_password;
    tokio::task::spawn_blocking(move || {
        let _keep = permit;
        update_admin_password(&db, &cur, &next)
    })
    .await
    .map_err(|e| AppError::Internal(format!("password update panicked: {e}")))??;

    let removal = Cookie::build((SESSION_COOKIE_NAME, ""))
        .http_only(true)
        .secure(state.cookie_secure)
        .same_site(SameSite::Lax)
        .path("/admin")
        .max_age(Duration::ZERO)
        .build();
    Ok((jar.add(removal), StatusCode::NO_CONTENT))
}
