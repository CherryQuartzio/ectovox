use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::config::db::Database;
use crate::error::AppError;

fn today_key() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

/// Approximate token estimate (~4 chars/token) used for daily budgets & UI context ring.
pub fn estimate_tokens(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    chars.div_ceil(4)
}

pub fn tokens_used_today(db: &Database) -> Result<u64, AppError> {
    let day = today_key();
    let count: Option<i64> = db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT tokens FROM usage_daily WHERE day = ?1",
            params![day],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;
    Ok(count.unwrap_or(0) as u64)
}

pub fn add_tokens_today(db: &Database, tokens: u64) -> Result<(), AppError> {
    if tokens == 0 {
        return Ok(());
    }
    let day = today_key();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO usage_daily (day, tokens) VALUES (?1, ?2)
             ON CONFLICT(day) DO UPDATE SET tokens = tokens + excluded.tokens",
            params![day, tokens as i64],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

pub fn budget_exceeded(db: &Database, limit: u64) -> Result<bool, AppError> {
    if limit == 0 {
        return Ok(false);
    }
    Ok(tokens_used_today(db)? >= limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_daily_usage_and_budget() {
        let db = Database::open_in_memory().unwrap();
        assert!(!budget_exceeded(&db, 100).unwrap());
        add_tokens_today(&db, 60).unwrap();
        assert_eq!(tokens_used_today(&db).unwrap(), 60);
        add_tokens_today(&db, 50).unwrap();
        assert!(budget_exceeded(&db, 100).unwrap());
    }
}
