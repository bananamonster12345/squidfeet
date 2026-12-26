//! Everything that starts a run without a person: schedules and webhooks.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, RawQuery, State, rejection::BytesRejection},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    routing::post,
};
use engine::{
    cron,
    definition::{Definition, Kind},
    step::{MAX_OUTPUT_BYTES, check_storable},
};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, types::Json as Jsonb};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    app::{App, ClientIp},
    audit::{self, Action},
    error::{AppError, Result},
    sessions::{CurrentUser, hash, random_hex},
    worker,
    workflows::{check_runnable, not_found},
};

pub const HOOKS: &str = "/hooks/";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/workflows/{id}/active", post(turn_on).delete(turn_off))
        .route("/api/workflows/{id}/hook", post(new_address))
        .route(
            "/hooks/{token}",
            post(receive).layer(DefaultBodyLimit::max(MAX_OUTPUT_BYTES)),
        )
}

fn next_due(definition: &Definition) -> Option<OffsetDateTime> {
    let Some(Kind::Schedule { cron, timezone }) = definition.trigger().map(|n| &n.kind) else {
        return None;
    };
    let next = cron::next(cron, timezone, OffsetDateTime::now_utc().unix_timestamp())
        .ok()
        .flatten()?;
    OffsetDateTime::from_unix_timestamp(next).ok()
}

/// The data of a run at this time.
pub fn scheduled_at(due: OffsetDateTime) -> Value {
    json!({ "scheduledAt": due.format(&Rfc3339).unwrap_or_default() })
}

/// Starts one due workflow. The run and the next time are saved together, so a crash can neither lose a
/// run nor start it twice. After a pause of the server, a missed schedule runs once, not once for each time.
pub async fn start_scheduled(db: &mut PgConnection) -> sqlx::Result<bool> {
    let due: Option<(Uuid, Uuid, OffsetDateTime, Jsonb<Definition>)> = sqlx::query_as(
        "SELECT w.id, v.id, w.next_run_at, v.definition
         FROM workflow w JOIN workflow_version v ON v.id = w.active_version_id
         WHERE w.next_run_at <= now() ORDER BY w.next_run_at LIMIT 1 FOR UPDATE OF w SKIP LOCKED",
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some((workflow, version, due, Jsonb(definition))) = due else {
        return Ok(false);
    };
    sqlx::query("UPDATE workflow SET next_run_at = $2 WHERE id = $1")
        .bind(workflow)
        .bind(next_due(&definition))
        .execute(&mut *db)
        .await?;
    if worker::start(db, workflow, version, "schedule", Some(scheduled_at(due)))
        .await?
        .is_none()
    {
        tracing::warn!(%workflow, "a scheduled run was left out, because too many runs are open");
    }
    Ok(true)
}

/// Freezes the saved draft and lets it start by itself. Repeating this replaces the active version.
async fn turn_on(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let row: Option<(String, Jsonb<Definition>, bool)> =
        sqlx::query_as("SELECT name, draft, hook_hash IS NOT NULL FROM workflow WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (name, Jsonb(definition), has_address) = row.ok_or_else(|| not_found("workflow"))?;
    check_runnable(&definition)?;
    let kind = definition.trigger().map(|n| &n.kind);
    if matches!(kind, Some(Kind::Manual { .. })) {
        let message =
            "This workflow starts when you press Run. Use a Schedule or Webhook step to start it by itself.";
        return Err(AppError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "starts_by_hand",
            message,
        ));
    }
    let version = worker::freeze(&mut tx, id, &definition).await?;
    sqlx::query("UPDATE workflow SET active_version_id = $2, next_run_at = $3 WHERE id = $1")
        .bind(id)
        .bind(version)
        .bind(next_due(&definition))
        .execute(&mut *tx)
        .await?;
    let address = match kind {
        Some(Kind::Webhook { .. }) if !has_address => Some(set_address(&mut tx, &app, id).await?),
        _ => None,
    };
    let detail = json!({ "workflow": id, "name": name });
    audit::record(
        &mut *tx,
        Action::WorkflowTurnedOn,
        Some(user.id),
        Some(&ip),
        detail,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "hookUrl": address })))
}

/// Runs that have started continue.
async fn turn_off(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let name: Option<String> = sqlx::query_scalar(
        "UPDATE workflow SET active_version_id = NULL, next_run_at = NULL WHERE id = $1 RETURNING name",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let detail = json!({ "workflow": id, "name": name.ok_or_else(|| not_found("workflow"))? });
    audit::record(
        &mut *tx,
        Action::WorkflowTurnedOff,
        Some(user.id),
        Some(&ip),
        detail,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

/// Replaces the webhook address. The old one stops working at once.
async fn new_address(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM workflow WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    let detail = json!({ "workflow": id, "name": name.ok_or_else(|| not_found("workflow"))? });
    let address = set_address(&mut tx, &app, id).await?;
    audit::record(
        &mut *tx,
        Action::WebhookAddressChanged,
        Some(user.id),
        Some(&ip),
        detail,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "hookUrl": address })))
}

async fn set_address(db: &mut PgConnection, app: &App, workflow: Uuid) -> sqlx::Result<String> {
    let token = random_hex::<32>();
    sqlx::query("UPDATE workflow SET hook_hash = $2 WHERE id = $1")
        .bind(workflow)
        .bind(hash(&token))
        .execute(db)
        .await?;
    Ok(format!("{}{HOOKS}{token}", app.public.url.trim_end_matches('/')))
}

/// Accepts a request from another service. The address itself is the password.
async fn receive(
    State(app): State<App>,
    Path(token): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<Value>)> {
    let body = body.map_err(|e| AppError::new(e.status(), "bad_request", e.body_text()))?;
    let mut tx = app.db.begin().await?;
    let found: Option<(Uuid, Uuid, Jsonb<Definition>)> = sqlx::query_as(
        "SELECT w.id, v.id, v.definition FROM workflow w JOIN workflow_version v ON v.id = w.active_version_id
         WHERE w.hook_hash = $1",
    )
    .bind(hash(&token))
    .fetch_optional(&mut *tx)
    .await?;
    let is_hook = |d: &Definition| matches!(d.trigger().map(|n| &n.kind), Some(Kind::Webhook { .. }));
    let (workflow, version, _) = found.filter(|(_, _, Jsonb(d))| is_hook(d)).ok_or_else(|| {
        let message = "No active workflow has this address.";
        AppError::new(StatusCode::NOT_FOUND, "not_found", message)
    })?;
    let data = describe(query.as_deref().unwrap_or(""), &headers, &body)?;
    let run = worker::start(&mut tx, workflow, version, "webhook", Some(data))
        .await?
        .ok_or_else(|| {
            let message = "Too many runs of this workflow are open.";
            AppError {
                retry_after: Some(60),
                ..AppError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_runs", message)
            }
        })?;
    tx.commit().await?;
    app.wake.notify_waiters();
    Ok((StatusCode::ACCEPTED, Json(json!({ "run": run }))))
}

fn describe(query: &str, headers: &HeaderMap, body: &[u8]) -> Result<Value> {
    let bad = |message: String| AppError::new(StatusCode::BAD_REQUEST, "invalid_input", message);
    let pairs = |text: &[u8]| -> Map<String, Value> {
        form_urlencoded::parse(text)
            .map(|(k, v)| (k.into_owned(), v.into_owned().into()))
            .collect()
    };
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let media = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let parsed = match media.as_str() {
        _ if body.is_empty() => Value::Null,
        "application/x-www-form-urlencoded" => pairs(body).into(),
        json if json == "application/json" || json.ends_with("+json") => {
            serde_json::from_slice(body).map_err(|e| bad(format!("The body is not valid JSON: {e}.")))?
        }
        _ => std::str::from_utf8(body)
            .map_err(|_| bad("The body is not text.".into()))?
            .into(),
    };
    // Logins have no place in the stored data of a run.
    let secret = ["authorization", "proxy-authorization", "cookie"];
    let headers: Map<String, Value> = headers
        .iter()
        .filter(|(name, _)| !secret.contains(&name.as_str()))
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.into())))
        .collect();
    let data = json!({ "body": parsed, "query": pairs(query.as_bytes()), "headers": headers });
    check_storable(&data).map_err(bad)?;
    Ok(data)
}
