use std::{collections::HashSet, time::Instant};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, migrate::Migrator};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    app::{App, VERSION},
    error::Result,
    sessions::CurrentUser,
};

/// Append only. A migration that has shipped is never edited: its checksum is verified at start.
pub static MIGRATIONS: Migrator = sqlx::migrate!();

const BACKUP_WARN_DAYS: i64 = 7;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/health/live", get(async || Json(json!({ "ok": true }))))
        .route("/api/health/ready", get(ready))
        .route("/api/system/status", get(status))
        .route("/api/audit", get(audit_log))
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Ok,
    Warning,
    Error,
}

#[derive(Serialize)]
struct Check {
    id: &'static str,
    label: &'static str,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Serialize)]
struct Outcome {
    state: Level,
    value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

fn ok(value: String) -> Outcome {
    Outcome {
        state: Level::Ok,
        value,
        note: None,
    }
}

fn warn_if(condition: bool, value: String, note: &str) -> Outcome {
    if condition {
        Outcome {
            state: Level::Warning,
            value,
            note: Some(note.into()),
        }
    } else {
        ok(value)
    }
}

/// Returns how many migrations are applied and how many are pending.
async fn migration_counts(db: &PgPool) -> sqlx::Result<(usize, usize)> {
    let applied: HashSet<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success")
        .fetch_all(db)
        .await?
        .into_iter()
        .collect();
    let pending = MIGRATIONS
        .iter()
        .filter(|m| !applied.contains(&m.version))
        .count();
    Ok((applied.len(), pending))
}

async fn check_database(db: &PgPool) -> sqlx::Result<Outcome> {
    let start = Instant::now();
    sqlx::query("SELECT 1").execute(db).await?;
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(warn_if(ms > 250.0, format!("{ms:.1} ms"), "Slower than 250 ms."))
}

async fn check_migrations(db: &PgPool) -> sqlx::Result<Outcome> {
    let (applied, pending) = migration_counts(db).await?;
    Ok(if pending == 0 {
        ok(format!("{applied} applied, 0 pending"))
    } else {
        Outcome {
            state: Level::Error,
            value: format!("{pending} pending"),
            note: Some("Restart the app to apply them.".into()),
        }
    })
}

async fn check_clock(db: &PgPool) -> sqlx::Result<Outcome> {
    let before = OffsetDateTime::now_utc();
    let theirs: OffsetDateTime = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(db)
        .await?;
    let middle = before + (OffsetDateTime::now_utc() - before) / 2;
    let difference: time::Duration = theirs - middle;
    let ms = difference.whole_milliseconds().abs();
    Ok(warn_if(
        ms > 2000,
        format!("{ms} ms"),
        "Session expiry and schedules may be wrong.",
    ))
}

async fn check_storage(db: &PgPool) -> sqlx::Result<Outcome> {
    let (size, version): (String, String) = sqlx::query_as(
        "SELECT pg_size_pretty(pg_database_size(current_database())), current_setting('server_version')",
    )
    .fetch_one(db)
    .await?;
    Ok(ok(format!("{size}, PostgreSQL {version}")))
}

async fn check_backup(db: &PgPool) -> sqlx::Result<Outcome> {
    let last: Option<(OffsetDateTime, Option<String>)> = sqlx::query_as(
        "SELECT at, detail->>'file' FROM audit_event WHERE action = 'backup.created' ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await?;
    let Some((at, file)) = last else {
        return Ok(warn_if(
            true,
            "Never".into(),
            "Run: docker compose run --rm backup",
        ));
    };
    let old = OffsetDateTime::now_utc() - at > time::Duration::days(BACKUP_WARN_DAYS);
    let note = format!("Older than {BACKUP_WARN_DAYS} days. Run: docker compose run --rm backup");
    let outcome = warn_if(old, at.format(&Rfc3339).unwrap_or_default(), &note);
    Ok(Outcome {
        note: outcome.note.or(file),
        ..outcome
    })
}

async fn run_checks(db: &PgPool) -> Vec<Check> {
    let results = [
        ("database", "Database round trip", check_database(db).await),
        ("migrations", "Database schema", check_migrations(db).await),
        ("clock", "Clock difference to database", check_clock(db).await),
        ("storage", "Database size", check_storage(db).await),
        ("backup", "Last backup", check_backup(db).await),
    ];
    results
        .into_iter()
        .map(|(id, label, result)| {
            let outcome = result.unwrap_or_else(|err| Outcome {
                state: Level::Error,
                value: "Check failed".into(),
                note: Some(err.to_string()),
            });
            Check { id, label, outcome }
        })
        .collect()
}

async fn ready(State(app): State<App>) -> (StatusCode, Json<Value>) {
    let ready = match migration_counts(&app.db).await {
        Ok((_, pending)) => pending == 0,
        Err(err) => {
            tracing::error!(%err, "not ready");
            false
        }
    };
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(json!({ "ok": ready })))
}

async fn status(State(app): State<App>, _user: CurrentUser) -> Json<Value> {
    Json(json!({
        "version": VERSION,
        "uptimeSeconds": app.started.elapsed().as_secs(),
        "checks": run_checks(&app.db).await,
    }))
}

#[derive(Deserialize)]
struct Page {
    before: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Event {
    id: String,
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    action: String,
    ip: Option<String>,
    actor: Option<String>,
    detail: Value,
}

async fn audit_log(
    State(app): State<App>,
    _user: CurrentUser,
    Query(page): Query<Page>,
) -> Result<Json<Value>> {
    const LIMIT: usize = 25;
    let mut events: Vec<Event> = sqlx::query_as(
        "SELECT e.id::text, e.at, e.action, e.ip, u.username AS actor, e.detail
         FROM audit_event e LEFT JOIN app_user u ON u.id = e.actor_user_id
         WHERE $1::bigint IS NULL OR e.id < $1 ORDER BY e.id DESC LIMIT $2",
    )
    .bind(page.before)
    .bind(LIMIT as i64 + 1)
    .fetch_all(&app.db)
    .await?;
    let more = events.len() > LIMIT;
    events.truncate(LIMIT);
    let next = events.last().filter(|_| more).map(|e| e.id.clone());
    Ok(Json(json!({ "events": events, "next": next })))
}
