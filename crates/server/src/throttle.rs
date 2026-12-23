use axum::http::StatusCode;
use sqlx::PgPool;

use crate::error::{AppError, Result};

const MAX_ATTEMPTS: i64 = 5;
const WINDOW_SECONDS: i64 = 15 * 60;

/// Records the attempt before the password is checked. Counting afterwards would let many
/// parallel guesses through before the first failure is written.
pub async fn take_attempt(db: &PgPool, key: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(key)
        .execute(&mut *tx)
        .await?;
    let (recent, wait): (i64, Option<i64>) = sqlx::query_as(
        "SELECT count(*), ceil($2 - extract(epoch FROM clock_timestamp() - min(at)))::bigint
         FROM login_attempt WHERE key = $1 AND at > clock_timestamp() - make_interval(secs => $2)",
    )
    .bind(key)
    .bind(WINDOW_SECONDS as f64)
    .fetch_one(&mut *tx)
    .await?;
    if recent >= MAX_ATTEMPTS {
        let wait = wait.unwrap_or(WINDOW_SECONDS).max(1);
        let message = format!("Too many attempts. Try again in {} min.", (wait + 59) / 60);
        return Err(AppError {
            retry_after: Some(wait),
            ..AppError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", message)
        });
    }
    sqlx::query("INSERT INTO login_attempt (key, at) VALUES ($1, clock_timestamp())")
        .bind(key)
        .execute(&mut *tx)
        .await?;
    Ok(tx.commit().await?)
}

pub async fn clear_attempts(db: &PgPool, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM login_attempt WHERE key = $1")
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}
