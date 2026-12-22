use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{StatusCode, request::Parts},
    routing::{get, post},
};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use serde::{Deserialize, Serialize};
use time::Duration;

use crate::auth::{
    SESSION_COOKIE_NAME, create_session, delete_session, update_admin_password, validate_session,
    verify_admin_password,
};
use crate::error::AppError;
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
    jar: CookieJar,
    Json(body): Json<LoginRequest>,
) -> Result<(CookieJar, Json<AuthStatusResponse>), AppError> {
    if !verify_admin_password(&state.db, &body.password)? {
        return Err(AppError::Unauthorized);
    }

    let ttl_days = state.current_config().access.session_ttl_days.max(1);
    let token = create_session(&state.db, ttl_days)?;

    let cookie = Cookie::build((SESSION_COOKIE_NAME, token))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/admin")
        .max_age(Duration::days(i64::from(ttl_days)))
        .build();

    Ok((
        jar.add(cookie),
        Json(AuthStatusResponse {
            authenticated: true,
        }),
    ))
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
    update_admin_password(&state.db, &body.current_password, &body.new_password)?;
    let removal = Cookie::build((SESSION_COOKIE_NAME, ""))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/admin")
        .max_age(Duration::ZERO)
        .build();
    Ok((jar.add(removal), StatusCode::NO_CONTENT))
}
