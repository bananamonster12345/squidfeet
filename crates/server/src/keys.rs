//! Access keys, with which AI apps use the MCP server in the name of a user.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    routing::{delete, get},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::App,
    audit::Action,
    error::{AppError, Body, Fields, Result},
    sessions::{Actor, hash, random_hex},
    workflows::not_found,
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/keys", get(list).post(create))
        .route("/api/keys/{id}", delete(remove))
}

/// What a key allows. Each level includes the ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Level {
    /// See workflows and runs.
    Read,
    /// Start and stop runs of workflows that exist.
    Run,
    /// Create and change workflows, and turn them on and off.
    Build,
}

/// The key that a request carries.
#[derive(sqlx::FromRow)]
pub struct Key {
    pub id: Uuid,
    #[sqlx(rename = "user_id")]
    pub user: Uuid,
    pub name: String,
    pub level: Level,
    stale: bool,
}

pub async fn check(app: &App, headers: &HeaderMap) -> Result<Option<Key>> {
    let token = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim());
    let Some(token) = token else {
        return Ok(None);
    };
    let key: Option<Key> = sqlx::query_as(
        "SELECT id, user_id, name, level, coalesce(last_used_at < now() - interval '1 minute', true) AS stale
         FROM access_key WHERE key_hash = $1",
    )
    .bind(hash(token))
    .fetch_optional(&app.db)
    .await?;
    if let Some(key) = key.as_ref().filter(|k| k.stale) {
        sqlx::query("UPDATE access_key SET last_used_at = now() WHERE id = $1")
            .bind(key.id)
            .execute(&app.db)
            .await?;
    }
    Ok(key)
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: Uuid,
    name: String,
    level: Level,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    last_used_at: Option<OffsetDateTime>,
}

async fn list(State(app): State<App>, actor: Actor) -> Result<Json<Vec<Entry>>> {
    let keys = sqlx::query_as(
        "SELECT id, name, level, created_at, last_used_at FROM access_key WHERE user_id = $1 ORDER BY created_at",
    )
    .bind(actor.user)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(keys))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    name: String,
    level: Level,
}

/// The answer is the only place where the key itself appears.
async fn create(
    State(app): State<App>,
    actor: Actor,
    Body(body): Body<Create>,
) -> Result<(StatusCode, Json<Value>)> {
    let name = body.name.trim();
    let problem = match name.chars().count() {
        0 => Some("Enter a name."),
        1..=60 if !name.contains('\0') => None,
        _ => Some("Use at most 60 characters."),
    };
    if let Some(problem) = problem {
        return Err(AppError::invalid(Fields::from([("name", problem)])));
    }
    // The prefix lets secret scanners and people recognise it.
    let key = format!("sqf_{}", random_hex::<32>());
    let mut tx = app.db.begin().await?;
    sqlx::query("INSERT INTO access_key (user_id, name, key_hash, level) VALUES ($1, $2, $3, $4)")
        .bind(actor.user)
        .bind(name)
        .bind(hash(&key))
        .bind(body.level)
        .execute(&mut *tx)
        .await?;
    let detail = json!({ "name": name, "level": body.level });
    actor.record(&mut *tx, Action::AccessKeyCreated, detail).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "key": key }))))
}

/// The key stops working at once.
async fn remove(State(app): State<App>, actor: Actor, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let name: Option<String> =
        sqlx::query_scalar("DELETE FROM access_key WHERE id = $1 AND user_id = $2 RETURNING name")
            .bind(id)
            .bind(actor.user)
            .fetch_optional(&mut *tx)
            .await?;
    let detail = json!({ "name": name.ok_or_else(|| not_found("access key"))? });
    actor.record(&mut *tx, Action::AccessKeyDeleted, detail).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
