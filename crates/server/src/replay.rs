//! Runs a workflow again from any step, with the recorded results of the steps before it.
//!
//! Approvals are never taken over. What follows an approval may differ this time, so a person decides anew.

use std::collections::{HashMap, HashSet};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::post,
};
use engine::{
    definition::{Definition, Kind},
    schedule::{Advance, Progress, advance, live_sources},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::types::Json as Jsonb;
use uuid::Uuid;

use crate::{
    app::App,
    audit::Action,
    credentials,
    error::{AppError, Body, Result},
    sessions::Actor,
    worker,
    workflows::{check_runnable, not_found, too_many_runs},
};

pub fn routes() -> Router<App> {
    Router::new().route("/api/runs/{id}/replay", post(handle))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    /// Without it, the whole run is repeated with the same data.
    #[serde(default)]
    pub from: Option<String>,
    /// Uses the workflow as it is saved now, instead of the version that ran.
    #[serde(default)]
    pub current: bool,
}

async fn handle(
    State(app): State<App>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(body): Body<Replay>,
) -> Result<(StatusCode, Json<Value>)> {
    let run = replay(&app, &actor, id, body).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": run }))))
}

/// Version, definition, status, data, and whether it is an item of a loop.
type Old = (Uuid, Jsonb<Definition>, String, Option<Value>, bool);

fn refuse(message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::UNPROCESSABLE_ENTITY, "cannot_replay", message)
}

/// The steps whose results stay valid: they are finished, unchanged in kind, and do not depend on `from`.
fn kept(
    definition: &Definition,
    old: &Definition,
    finished: &HashMap<String, Progress>,
    from: &str,
) -> HashSet<String> {
    let mut kept: HashSet<String> = definition
        .nodes
        .iter()
        .filter(|n| n.id != from && !matches!(n.kind, Kind::Approval { .. }))
        .filter(|n| {
            let same_kind = old
                .node(&n.id)
                .is_some_and(|o| std::mem::discriminant(&o.kind) == std::mem::discriminant(&n.kind));
            let ended = match finished.get(&n.id) {
                Some(Progress::Done(output)) => n.has_output(output),
                Some(Progress::Skipped) => true,
                _ => false,
            };
            same_kind && ended
        })
        .map(|n| n.id.clone())
        .collect();
    // A step after one that runs again must run again too. So must one that is reached in another way now.
    loop {
        let fits = |id: &str| {
            let live = !live_sources(definition, finished, id).is_empty();
            let is_start = definition.node(id).is_some_and(|n| n.kind.is_trigger());
            definition.incoming(id).all(|e| kept.contains(&e.from))
                && (is_start || live == matches!(finished.get(id), Some(Progress::Done(_))))
        };
        let lost: Vec<String> = kept.iter().filter(|id| !fits(id)).cloned().collect();
        if lost.is_empty() {
            return kept;
        }
        kept.retain(|id| !lost.contains(id));
    }
}

pub async fn replay(app: &App, actor: &Actor, run: Uuid, wanted: Replay) -> Result<Uuid> {
    let mut tx = app.db.begin().await?;
    // The lock keeps two simultaneous starts from creating the same version number.
    let workflow: Option<(Uuid, String, Jsonb<Definition>)> = sqlx::query_as(
        "SELECT w.id, w.name, w.draft FROM workflow w WHERE w.id = (SELECT workflow_id FROM execution WHERE id = $1)
         FOR UPDATE",
    )
    .bind(run)
    .fetch_optional(&mut *tx)
    .await?;
    let (workflow, name, Jsonb(draft)) = workflow.ok_or_else(|| not_found("run"))?;
    let found: Option<Old> = sqlx::query_as(
        "SELECT e.version_id, v.definition, e.status, e.trigger_data, e.parent_id IS NOT NULL
         FROM execution e JOIN workflow_version v ON v.id = e.version_id WHERE e.id = $1",
    )
    .bind(run)
    .fetch_optional(&mut *tx)
    .await?;
    let (version, Jsonb(old), status, data, is_item) = found.ok_or_else(|| not_found("run"))?;
    if status == "running" {
        return Err(refuse("This run is still open. Stop it or wait until it ends."));
    }
    if is_item {
        return Err(refuse(
            "An item of a loop cannot run again alone. Run the loop step again in the run above it.",
        ));
    }
    let definition = if wanted.current { draft } else { old.clone() };
    check_runnable(&definition)?;
    credentials::check_allowed(&mut tx, workflow, &definition).await?;
    let version = if wanted.current {
        worker::freeze(&mut tx, workflow, &definition).await?
    } else {
        version
    };
    let level = definition.level(None);
    let start = level.trigger().map(|n| n.id.clone()).unwrap_or_default();
    let from = wanted.from.unwrap_or_else(|| start.clone());
    if level.node(&from).is_none() {
        return Err(refuse(if definition.node(&from).is_some() {
            "This step is repeated by a loop. Choose the loop step instead."
        } else {
            "This step does not exist in that version of the workflow."
        }));
    }

    let state: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT node_id, status, output_name FROM step WHERE execution_id = $1 AND status IN ('succeeded', 'skipped')",
    )
    .bind(run)
    .fetch_all(&mut *tx)
    .await?;
    let finished: HashMap<String, Progress> = state
        .into_iter()
        .map(|(node, _, output)| (node, output.map_or(Progress::Skipped, Progress::Done)))
        .collect();
    let kept = kept(&level, &old, &finished, &from);
    // The start step gives what it gave before, unless it is another kind of start now.
    let data = match data {
        Some(data) => Some(data),
        None => sqlx::query_scalar(
            "SELECT output FROM step WHERE execution_id = $1 AND node_id = $2 AND status = 'succeeded'",
        )
        .bind(run)
        .bind(&start)
        .fetch_optional(&mut *tx)
        .await?
        .flatten(),
    };
    let new = worker::create(&mut tx, workflow, version, "replay", data)
        .await?
        .ok_or_else(too_many_runs)?;
    sqlx::query("UPDATE execution SET replay_of = $2 WHERE id = $1")
        .bind(new)
        .bind(run)
        .execute(&mut *tx)
        .await?;
    if kept.contains(&start) {
        let ids: Vec<&String> = kept.iter().collect();
        sqlx::query(
            "INSERT INTO step (execution_id, node_id, status, run_at, attempt, input, output_name, output, error,
                               started_at, finished_at, reused)
             SELECT $1, node_id, status, run_at, attempt, input, output_name, output, error, started_at, finished_at, true
             FROM step WHERE execution_id = $2 AND node_id = ANY($3)",
        )
        .bind(new)
        .bind(run)
        .bind(ids)
        .execute(&mut *tx)
        .await?;
        let progress = finished.into_iter().filter(|(id, _)| kept.contains(id)).collect();
        let next = advance(&level, &progress);
        if next.ready.is_empty() || next.skipped.contains(&from) {
            return Err(refuse(
                "The run took another way and never reached this step. Choose an earlier step.",
            ));
        }
        worker::queue(&mut tx, new, &next).await?;
    } else {
        let first = Advance {
            ready: vec![start],
            skipped: Vec::new(),
        };
        worker::queue(&mut tx, new, &first).await?;
    }
    let detail = json!({ "workflow": workflow, "name": name, "run": new, "replayOf": run, "step": from });
    actor.record(&mut *tx, Action::RunStarted, detail).await?;
    tx.commit().await?;
    app.wake.notify_waiters();
    Ok(new)
}
