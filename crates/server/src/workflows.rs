use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use engine::{
    definition::{Definition, Kind},
    step::has_null_character,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json as Jsonb};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::App,
    audit::Action,
    credentials,
    error::{AppError, Body, Fields, Result},
    loops,
    sessions::Actor,
    triggers::scheduled_at,
    worker::{self, Ending, lock_open_step, settle},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/workflows", get(list).post(create))
        .route("/api/workflows/{id}", get(read).put(save).delete(remove))
        .route("/api/workflows/{id}/runs", post(start))
        .route("/api/runs", get(list_runs))
        .route("/api/runs/{id}", get(read_run))
        .route("/api/runs/{id}/stop", post(stop))
        .route("/api/runs/{id}/steps/{node}/decision", post(decide))
        .route("/api/runs/{id}/steps/{node}/uncertain", post(resolve_uncertain))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

pub fn not_found(what: &str) -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        format!("This {what} does not exist. It may have been deleted."),
    )
}

pub fn too_many_runs() -> AppError {
    let message = format!(
        "{} runs of this workflow are open. Stop or finish some first.",
        worker::MAX_OPEN_RUNS
    );
    AppError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_runs", message)
}

fn check_name(name: &str) -> Result<()> {
    let problem = match name.chars().count() {
        0 => "Enter a name.",
        1..=100 if !name.contains('\0') => return Ok(()),
        _ => "Use at most 100 characters.",
    };
    Err(AppError::invalid(Fields::from([("name", problem)])))
}

/// The database cannot store this character.
fn check_text(definition: &Value) -> Result<()> {
    if has_null_character(definition) {
        let message = "The workflow contains a null character.";
        return Err(AppError::new(StatusCode::BAD_REQUEST, "invalid_input", message));
    }
    Ok(())
}

// Workflows

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: Uuid,
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub active: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub next_run_at: Option<OffsetDateTime>,
    pub last_run_status: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_run_at: Option<OffsetDateTime>,
}

pub async fn list(State(app): State<App>, _actor: Actor) -> Result<Json<Vec<Summary>>> {
    let rows = sqlx::query_as(
        "SELECT w.id, w.name, w.updated_at, w.active_version_id IS NOT NULL AS active, w.next_run_at, r.status AS last_run_status, r.started_at AS last_run_at
         FROM workflow w
         LEFT JOIN LATERAL (
           SELECT status, started_at FROM execution WHERE workflow_id = w.id AND parent_id IS NULL ORDER BY started_at DESC LIMIT 1) r ON true
         ORDER BY w.updated_at DESC",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub name: String,
    /// Without it, the workflow has only a start step.
    pub definition: Option<Definition>,
}

pub async fn create(
    State(app): State<App>,
    actor: Actor,
    Body(body): Body<Create>,
) -> Result<(StatusCode, Json<Value>)> {
    let name = body.name.trim();
    check_name(name)?;
    let draft = match body.definition {
        Some(definition) => json!(definition),
        None => json!({ "schemaVersion": 1, "edges": [], "nodes": [{
            "id": "start", "name": "Start", "type": "manual", "config": { "input": {} }, "position": { "x": 0, "y": 0 },
        }]}),
    };
    check_text(&draft)?;
    let mut tx = app.db.begin().await?;
    let id: Uuid = sqlx::query_scalar("INSERT INTO workflow (name, draft) VALUES ($1, $2) RETURNING id")
        .bind(name)
        .bind(draft)
        .fetch_one(&mut *tx)
        .await?;
    let detail = json!({ "workflow": id, "name": name });
    actor.record(&mut *tx, Action::WorkflowCreated, detail).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

pub async fn read(State(app): State<App>, _actor: Actor, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let row: Option<Draft> = sqlx::query_as(
        "SELECT w.name, w.draft, w.revision, v.number AS version, v.definition = w.draft AS version_is_current,
                w.next_run_at, w.hook_hash IS NOT NULL AS has_hook
         FROM workflow w LEFT JOIN workflow_version v ON v.id = w.active_version_id WHERE w.id = $1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let row = row.ok_or_else(|| not_found("workflow"))?;
    let next = row.next_run_at.and_then(|t| t.format(&Rfc3339).ok());
    let active = row
        .version
        .map(|version| json!({ "version": version, "isCurrent": row.version_is_current, "nextRunAt": next }));
    let problems = row.draft.problems();
    Ok(Json(json!({
        "id": id, "name": row.name, "definition": row.draft, "revision": row.revision, "problems": problems,
        "active": active, "hasHook": row.has_hook,
    })))
}

#[derive(sqlx::FromRow)]
struct Draft {
    name: String,
    draft: Jsonb<Definition>,
    revision: i32,
    /// The version that starts by itself.
    version: Option<i32>,
    version_is_current: Option<bool>,
    next_run_at: Option<OffsetDateTime>,
    has_hook: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub name: String,
    pub definition: Definition,
    /// The revision that the editor loaded.
    pub revision: i32,
}

/// Saves a draft. It may still have problems, which are returned.
pub async fn save(
    State(app): State<App>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(body): Body<Save>,
) -> Result<Json<Value>> {
    let name = body.name.trim();
    check_name(name)?;
    let definition = json!(body.definition);
    check_text(&definition)?;
    let mut tx = app.db.begin().await?;
    let revision: Option<i32> = sqlx::query_scalar(
        "UPDATE workflow SET name = $2, draft = $3, revision = revision + 1, updated_at = now()
         WHERE id = $1 AND revision = $4 RETURNING revision",
    )
    .bind(id)
    .bind(name)
    .bind(definition)
    .bind(body.revision)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(revision) = revision else {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM workflow WHERE id = $1)")
            .bind(id)
            .fetch_one(&app.db)
            .await?;
        return Err(if exists {
            let message = "This workflow was changed in another window. Reload to see the newer version.";
            AppError::new(StatusCode::CONFLICT, "changed_elsewhere", message)
        } else {
            not_found("workflow")
        });
    };
    // A person sees their own edits. The edits of an AI app are recorded, so that they are seen too.
    if actor.key.is_some() {
        let detail = json!({ "workflow": id, "name": name, "revision": revision });
        actor.record(&mut *tx, Action::WorkflowChanged, detail).await?;
    }
    tx.commit().await?;
    Ok(Json(
        json!({ "revision": revision, "problems": body.definition.problems() }),
    ))
}

async fn remove(State(app): State<App>, actor: Actor, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    // This kind of lock lets workers finish what they have begun.
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM workflow WHERE id = $1 FOR NO KEY UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let name = name.ok_or_else(|| not_found("workflow"))?;
    loops::lock_runs(&mut tx, id).await?;
    sqlx::query("DELETE FROM workflow WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let detail = json!({ "workflow": id, "name": name });
    actor.record(&mut *tx, Action::WorkflowDeleted, detail).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

// Runs

pub fn check_runnable(definition: &Definition) -> Result<()> {
    let problems = definition.problems();
    let Some(problem) = problems.first() else {
        return Ok(());
    };
    let place = problem
        .node
        .as_ref()
        .map(|n| format!("{n}: "))
        .unwrap_or_default();
    let message = format!("The workflow cannot run yet. {place}{}", problem.message);
    Err(AppError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "has_problems",
        message,
    ))
}

async fn start(
    State(app): State<App>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<Value>)> {
    let run = start_draft(&app, &actor, id, None).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": run }))))
}

/// Runs the saved draft. The data replaces what the start step would give.
pub async fn start_draft(app: &App, actor: &Actor, id: Uuid, data: Option<Value>) -> Result<Uuid> {
    let mut tx = app.db.begin().await?;
    // The lock keeps two simultaneous starts from creating the same version number.
    let row: Option<(String, Jsonb<Definition>)> =
        sqlx::query_as("SELECT name, draft FROM workflow WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (name, Jsonb(definition)) = row.ok_or_else(|| not_found("workflow"))?;
    check_runnable(&definition)?;
    credentials::check_allowed(&mut tx, id, &definition).await?;
    let data = data.or_else(|| match definition.trigger().map(|n| &n.kind) {
        Some(Kind::Webhook { sample }) => Some(sample.clone()),
        Some(Kind::Schedule { .. }) => Some(scheduled_at(OffsetDateTime::now_utc())),
        _ => None,
    });
    let version = worker::freeze(&mut tx, id, &definition).await?;
    let trigger = if actor.key.is_some() { "mcp" } else { "manual" };
    let run = worker::start(&mut tx, id, version, trigger, data)
        .await?
        .ok_or_else(too_many_runs)?;
    let detail = json!({ "workflow": id, "name": name, "run": run });
    actor.record(&mut *tx, Action::RunStarted, detail).await?;
    tx.commit().await?;
    app.wake.notify_waiters();
    Ok(run)
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: Uuid,
    pub workflow_id: Uuid,
    pub workflow_name: String,
    pub version: i32,
    pub trigger: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// The run with the loop, if this is an item of one.
    pub parent_id: Option<Uuid>,
    pub parent_node: Option<String>,
    pub item_index: Option<i32>,
    pub replay_of: Option<Uuid>,
}

/// A run in which nothing can continue without time passing or a person deciding is shown as waiting. The
/// items of its loops count too, and an ended item means that the loop is about to continue.
const RUNS: &str = "SELECT e.id, e.workflow_id, w.name AS workflow_name, v.number AS version, e.trigger, e.started_at, e.finished_at,
    e.parent_id, e.parent_node, e.item_index, e.replay_of,
    CASE WHEN e.status = 'running'
          AND NOT EXISTS (
            WITH RECURSIVE part AS (
              SELECT e.id, true AS open UNION ALL
              SELECT c.id, c.status = 'running' FROM execution c JOIN part ON c.parent_id = part.id
              WHERE part.open AND (c.status = 'running' OR NOT c.accounted))
            SELECT FROM part WHERE NOT part.open
              OR EXISTS (SELECT FROM step s WHERE s.execution_id = part.id AND s.status IN ('queued', 'running')))
         THEN 'waiting' ELSE e.status END AS status
    FROM execution e JOIN workflow w ON w.id = e.workflow_id JOIN workflow_version v ON v.id = e.version_id";

/// The state of a run, if it exists.
pub async fn status(db: &PgPool, run: Uuid) -> sqlx::Result<Option<String>> {
    let sql = format!("SELECT status FROM ({RUNS} WHERE e.id = $1) r");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(run)
        .fetch_optional(db)
        .await
}

#[derive(Deserialize)]
pub struct Filter {
    pub workflow: Option<Uuid>,
}

pub async fn list_runs(
    State(app): State<App>,
    _actor: Actor,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<Run>>> {
    let sql = format!(
        "{RUNS} WHERE e.parent_id IS NULL AND ($1::uuid IS NULL OR e.workflow_id = $1) ORDER BY e.started_at DESC LIMIT 100"
    );
    let runs = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(filter.workflow)
        .fetch_all(&app.db)
        .await?;
    Ok(Json(runs))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Step {
    node_id: String,
    status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    run_at: Option<OffsetDateTime>,
    attempt: i32,
    input: Option<Value>,
    output_name: Option<String>,
    output: Option<Value>,
    error: Option<String>,
    question: Option<String>,
    /// Identifies the exact content of an approval. The decision must name it.
    content_hash: Option<String>,
    decided_by: Option<String>,
    /// The result was taken over from the run that this one repeats.
    reused: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    finished_at: Option<OffsetDateTime>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Attempt {
    node_id: String,
    attempt: i32,
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    finished_at: Option<OffsetDateTime>,
    outcome: Option<String>,
    error: Option<String>,
    /// What an HTTP step sent.
    request: Option<Value>,
}

/// The lengths keep the message and the data apart, so moving text from one to the other changes the hash.
const CONTENT_HASH: &str = "CASE WHEN s.question IS NOT NULL THEN
    encode(sha256(convert_to(length(s.question) || ':' || s.question || s.output::text, 'UTF8')), 'hex') END";

pub async fn read_run(State(app): State<App>, _actor: Actor, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    // One snapshot, so that the parts of the answer fit together while the run continues.
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let run: Option<Run> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{RUNS} WHERE e.id = $1")))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    let run = run.ok_or_else(|| not_found("run"))?;
    let definition: Value = sqlx::query_scalar(
        "SELECT v.definition FROM execution e JOIN workflow_version v ON v.id = e.version_id WHERE e.id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let sql = format!(
        "SELECT s.node_id, s.status, s.run_at, s.attempt, s.input, s.output_name, s.output, s.error, s.question,
                {CONTENT_HASH} AS content_hash, u.username AS decided_by, s.reused, s.started_at, s.finished_at
         FROM step s LEFT JOIN app_user u ON u.id = s.decided_by
         WHERE s.execution_id = $1 ORDER BY s.started_at NULLS LAST, s.node_id"
    );
    let steps: Vec<Step> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let attempts: Vec<Attempt> = sqlx::query_as(
        "SELECT node_id, attempt, started_at, finished_at, outcome, error, request FROM step_attempt
         WHERE execution_id = $1 ORDER BY started_at, attempt",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let sql = format!("{RUNS} WHERE e.parent_id = $1 ORDER BY e.parent_node, e.item_index");
    let items: Vec<Run> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({ "run": i.id, "nodeId": i.parent_node, "index": i.item_index, "status": i.status }))
        .collect();
    Ok(Json(json!({
        "run": run, "definition": definition, "steps": steps, "attempts": attempts, "items": items,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Decision {
    approve: bool,
    content_hash: String,
}

async fn decide(
    State(app): State<App>,
    actor: Actor,
    Path((run, node)): Path<(Uuid, String)>,
    Body(body): Body<Decision>,
) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let open = lock_open_step(&mut tx, run, &node, "waiting").await?.is_some();
    let sql = format!("SELECT {CONTENT_HASH} FROM step s WHERE execution_id = $1 AND node_id = $2");
    let hash: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(run)
        .bind(&node)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
    let Some(hash) = hash.filter(|_| open) else {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "not_waiting",
            "This step is not waiting for a decision.",
        ));
    };
    if hash != body.content_hash {
        let message = "The content changed after you opened it. Reload and check it again.";
        return Err(AppError::new(StatusCode::CONFLICT, "content_changed", message));
    }
    sqlx::query("UPDATE step SET decided_by = $3 WHERE execution_id = $1 AND node_id = $2")
        .bind(run)
        .bind(&node)
        .bind(actor.user)
        .execute(&mut *tx)
        .await?;
    let output = if body.approve { "approved" } else { "rejected" };
    settle(
        &mut tx,
        run,
        &node,
        Ending::Completed {
            output: output.into(),
            data: None,
        },
    )
    .await?;
    let detail = json!({ "run": run, "step": node, "decision": output, "contentHash": hash });
    actor.record(&mut *tx, Action::ApprovalDecided, detail).await?;
    tx.commit().await?;
    app.wake.notify_waiters();
    Ok(Json(json!({ "ok": true })))
}

pub async fn stop(State(app): State<App>, actor: Actor, Path(run): Path<Uuid>) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    if !worker::cancel(&mut tx, run).await? {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "not_running",
            "This run has already ended.",
        ));
    }
    let detail = json!({ "run": run });
    actor.record(&mut *tx, Action::RunStopped, detail).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UncertainDecision {
    send_again: bool,
}

/// A person found out whether a request arrived. Either it is sent again, or the run continues without its answer.
async fn resolve_uncertain(
    State(app): State<App>,
    actor: Actor,
    Path((run, node)): Path<(Uuid, String)>,
    Body(body): Body<UncertainDecision>,
) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    if lock_open_step(&mut tx, run, &node, "uncertain").await?.is_none() {
        let message = "This step is not waiting for that decision.";
        return Err(AppError::new(StatusCode::CONFLICT, "not_waiting", message));
    }
    sqlx::query(
        "UPDATE step SET decided_by = $3, error = NULL, run_at = now(),
                         status = CASE WHEN $4 THEN 'queued' ELSE status END
         WHERE execution_id = $1 AND node_id = $2",
    )
    .bind(run)
    .bind(&node)
    .bind(actor.user)
    .bind(body.send_again)
    .execute(&mut *tx)
    .await?;
    if !body.send_again {
        let data = json!({ "status": null, "headers": {}, "body": null });
        settle(
            &mut tx,
            run,
            &node,
            Ending::Completed {
                output: "main".into(),
                data: Some(data),
            },
        )
        .await?;
    }
    let decision = if body.send_again {
        "send again"
    } else {
        "it arrived"
    };
    let detail = json!({ "run": run, "step": node, "decision": decision });
    actor
        .record(&mut *tx, Action::UncertainStepDecided, detail)
        .await?;
    tx.commit().await?;
    app.wake.notify_waiters();
    Ok(Json(json!({ "ok": true })))
}
