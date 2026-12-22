pub mod routes;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use rand::RngExt;
use rusqlite::params;
use sha2::{Digest, Sha256};

use crate::config::db::Database;
use crate::error::AppError;

pub const SESSION_COOKIE_NAME: &str = "ectovox_session";

/// Hash a plaintext password with Argon2id and a fresh random salt.
pub fn hash_password(password: &str) -> Result<String, AppError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(format!("password hashing failed: {e}")))
}

/// Verify a plaintext password against a stored Argon2id PHC string.
pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Generate a cryptographically random opaque session token (32 bytes, URL-safe base64).
pub fn generate_session_token() -> String {
    let bytes: [u8; 32] = rand::rng().random();
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Hash an opaque session token with SHA-256 before storing in SQLite.
pub fn hash_session_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    let digest = hasher.finalize();
    URL_SAFE_NO_PAD.encode(digest)
}

/// Seed the initial admin password hash from `ECTOVOX_ADMIN_PASSWORD` if `admin_auth` is empty.
pub fn bootstrap_admin_password(db: &Database, initial_password: &str) -> Result<bool, AppError> {
    let exists: bool = db.with_conn(|conn| {
        let count: i64 = conn
            .query_row("SELECT count(*) FROM admin_auth WHERE id = 1", [], |r| {
                r.get(0)
            })
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(count > 0)
    })?;

    if exists {
        return Ok(false);
    }
    if initial_password.trim().is_empty() {
        return Err(AppError::Internal(
            "ECTOVOX_ADMIN_PASSWORD must be set on first boot".into(),
        ));
    }
    if initial_password.trim() == "change-me-on-first-boot" {
        return Err(AppError::Internal(
            "Refusing to bootstrap with placeholder password 'change-me-on-first-boot'".into(),
        ));
    }

    let hash = hash_password(initial_password)?;
    let now = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO admin_auth (id, password_hash, updated_at) VALUES (1, ?1, ?2)",
            params![hash, now],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })?;
    Ok(true)
}

pub fn verify_admin_password(db: &Database, candidate: &str) -> Result<bool, AppError> {
    let stored: Option<String> = db.with_read_conn(|conn| {
        let res = conn.query_row(
            "SELECT password_hash FROM admin_auth WHERE id = 1",
            [],
            |r| r.get(0),
        );
        match res {
            Ok(h) => Ok(Some(h)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(AppError::Internal(e.to_string())),
        }
    })?;
    Ok(stored
        .map(|h| verify_password(candidate, &h))
        .unwrap_or(false))
}

pub fn update_admin_password(
    db: &Database,
    current_password: &str,
    new_password: &str,
) -> Result<(), AppError> {
    if new_password.len() < 8 {
        return Err(AppError::BadRequest(
            "New password must be at least 8 characters".into(),
        ));
    }
    if !verify_admin_password(db, current_password)? {
        return Err(AppError::BadRequest("Current password is incorrect".into()));
    }
    let hash = hash_password(new_password)?;
    let now = Utc::now().to_rfc3339();
    db.with_conn_mut(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        tx.execute(
            "UPDATE admin_auth SET password_hash = ?1, updated_at = ?2 WHERE id = 1",
            params![hash, now],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        // Revoke all existing sessions on password rotation.
        tx.execute("DELETE FROM sessions", [])
            .map_err(|e| AppError::Internal(e.to_string()))?;
        tx.commit().map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

pub fn create_session(db: &Database, ttl_days: u32) -> Result<String, AppError> {
    let token = generate_session_token();
    let token_hash = hash_session_token(&token);
    let now = Utc::now();
    let safe_days = ttl_days.clamp(1, 365);
    let expires = now + Duration::days(i64::from(safe_days));
    db.with_conn(|conn| {
        // Periodically clear expired sessions so the table stays bounded.
        let _ = conn.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            params![now.to_rfc3339()],
        );
        conn.execute(
            "INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?1, ?2, ?3)",
            params![token_hash, now.to_rfc3339(), expires.to_rfc3339()],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })?;
    Ok(token)
}

pub fn validate_session(db: &Database, token: &str) -> Result<bool, AppError> {
    if token.is_empty() {
        return Ok(false);
    }
    let token_hash = hash_session_token(token);
    let row: Option<String> = db.with_read_conn(|conn| {
        let res = conn.query_row(
            "SELECT expires_at FROM sessions WHERE token_hash = ?1",
            params![token_hash],
            |r| r.get(0),
        );
        match res {
            Ok(exp) => Ok(Some(exp)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(AppError::Internal(e.to_string())),
        }
    })?;

    let Some(exp_str) = row else {
        return Ok(false);
    };
    let Ok(exp) = DateTime::parse_from_rfc3339(&exp_str) else {
        delete_session(db, token)?;
        return Ok(false);
    };
    if exp.with_timezone(&Utc) <= Utc::now() {
        delete_session(db, token)?;
        return Ok(false);
    }
    Ok(true)
}

pub fn delete_session(db: &Database, token: &str) -> Result<(), AppError> {
    if token.is_empty() {
        return Ok(());
    }
    let token_hash = hash_session_token(token);
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            params![token_hash],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_and_verify() {
        let h = hash_password("correct horse battery staple").unwrap();
        assert!(verify_password("correct horse battery staple", &h));
        assert!(!verify_password("wrong password", &h));
    }

    #[test]
    fn session_lifecycle_and_password_rotation() {
        let db = Database::open_in_memory().unwrap();
        assert!(bootstrap_admin_password(&db, "initial-pw").unwrap());
        assert!(!bootstrap_admin_password(&db, "ignored-pw").unwrap());

        assert!(verify_admin_password(&db, "initial-pw").unwrap());
        assert!(!verify_admin_password(&db, "wrong-pw").unwrap());

        let token = create_session(&db, 7).unwrap();
        assert!(validate_session(&db, &token).unwrap());

        update_admin_password(&db, "initial-pw", "new-strong-pw").unwrap();
        assert!(!validate_session(&db, &token).unwrap());
        assert!(verify_admin_password(&db, "new-strong-pw").unwrap());

        let token2 = create_session(&db, 7).unwrap();
        delete_session(&db, &token2).unwrap();
        assert!(!validate_session(&db, &token2).unwrap());
    }
}
