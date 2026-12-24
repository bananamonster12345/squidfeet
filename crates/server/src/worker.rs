//! Runs the steps of all workflows.
//!
//! Three rules make a run survive a crash at any moment:
//!
//! 1. Saving a result, deciding what follows and queueing it happen in one transaction.
//! 2. A worker holds a step only for the time of its lease. Afterwards another worker may take it.
//! 3. Each claim raises the attempt number, and only the latest attempt may save. A worker that was slow
//!    rather than dead therefore cannot overwrite a newer result.
//!
//! Locks are always taken in the order execution, then step.

use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use engine::{
    definition::{Definition, Kind},
    schedule::{Progress, advance, live_sources},
    step::{Outcome, run},
};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use tokio::sync::Notify;
use uuid::Uuid;

/// A step that was interrupted this often probably causes the crashes itself.
const MAX_ATTEMPTS: i32 = 5;

#[derive(Clone)]
pub struct Worker {
    db: PgPool,
    lease: Duration,
    wake: Arc<Notify>,
    /// For tests only: the number of checkpoints until the worker stops as if it had been killed.
    kill_after: Option<Arc<AtomicI64>>,
}

#[derive(Debug)]
pub enum Stop {
    Database(sqlx::Error),
    Killed,
}

impl From<sqlx::Error> for Stop {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

/// How a step ended.
pub enum Ending {
    Completed { output: String, data: Option<Value> },
    Failed(String),
}

struct Claim {
    execution: Uuid,
    node: String,
    attempt: i32,
}

impl Worker {
    pub fn new(db: PgPool, wake: Arc<Notify>) -> Self {
        Self {
            db,
            lease: Duration::from_secs(30),
            wake,
            kill_after: None,
        }
    }

    /// A worker that disappears at its `checkpoint`-th opportunity. Its lease ends at once.
    pub fn doomed(db: PgPool, checkpoint: i64) -> Self {
        let kill_after = Some(Arc::new(AtomicI64::new(checkpoint)));
        Self {
            lease: Duration::ZERO,
            kill_after,
            ..Self::new(db, Arc::default())
        }
    }

    fn checkpoint(&self) -> Result<(), Stop> {
        match &self.kill_after {
            Some(left) if left.fetch_sub(1, Ordering::SeqCst) <= 0 => Err(Stop::Killed),
            _ => Ok(()),
        }
    }

    pub async fn run_forever(self) {
        loop {
            match self.run_one().await {
                Ok(true) => {}
                Ok(false) => {
                    // The timeout finds delays that ended and leases of workers that died.
                    let _ = tokio::time::timeout(Duration::from_millis(500), self.wake.notified()).await;
                }
                Err(err) => {
                    tracing::error!(?err, "the worker could not continue, trying again");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    /// Does one piece of work. Returns false if nothing was due.
    pub async fn run_one(&self) -> Result<bool, Stop> {
        self.recover().await?;
        if self.end_delay().await? {
            return Ok(true);
        }
        let Some(claim) = self.claim().await? else {
            return Ok(false);
        };
        self.checkpoint()?;
        self.execute(claim).await?;
        Ok(true)
    }

    /// Returns steps of dead workers to the queue.
    async fn recover(&self) -> Result<(), Stop> {
        let lost: Vec<(Uuid, String, i32)> = sqlx::query_as(
            "WITH lost AS (
               UPDATE step SET status = 'queued', run_at = now(), lease_until = NULL
               WHERE status = 'running' AND lease_until < now()
               RETURNING execution_id, node_id, attempt)
             UPDATE step_attempt a SET outcome = 'interrupted', finished_at = now() FROM lost
             WHERE (a.execution_id, a.node_id, a.attempt) = (lost.execution_id, lost.node_id, lost.attempt)
             RETURNING a.execution_id, a.node_id, a.attempt",
        )
        .fetch_all(&self.db)
        .await?;
        for (execution, node, attempt) in lost {
            tracing::warn!(%execution, node, attempt, "a step was interrupted");
            if attempt >= MAX_ATTEMPTS {
                let error = format!("The step was interrupted {attempt} times, so it was stopped.");
                let mut tx = self.db.begin().await?;
                if lock_open_step(&mut tx, execution, &node, "queued").await? == Some(attempt) {
                    settle(&mut tx, execution, &node, Ending::Failed(error)).await?;
                }
                tx.commit().await?;
            }
        }
        Ok(())
    }

    async fn end_delay(&self) -> Result<bool, Stop> {
        let due: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT execution_id, node_id FROM step WHERE status = 'waiting' AND run_at <= now() ORDER BY run_at LIMIT 1",
        )
        .fetch_optional(&self.db)
        .await?;
        let Some((execution, node)) = due else {
            return Ok(false);
        };
        let mut tx = self.db.begin().await?;
        // Another worker may have been faster.
        if lock_open_step(&mut tx, execution, &node, "waiting")
            .await?
            .is_some()
        {
            settle(
                &mut tx,
                execution,
                &node,
                Ending::Completed {
                    output: "main".into(),
                    data: None,
                },
            )
            .await?;
        }
        self.checkpoint()?;
        tx.commit().await?;
        self.wake.notify_waiters();
        self.checkpoint()?;
        Ok(true)
    }

    async fn claim(&self) -> Result<Option<Claim>, Stop> {
        let mut tx = self.db.begin().await?;
        let claimed: Option<(Uuid, String, i32)> = sqlx::query_as(
            "UPDATE step SET status = 'running', attempt = attempt + 1, started_at = coalesce(started_at, now()),
                             lease_until = now() + make_interval(secs => $1)
             WHERE (execution_id, node_id) = (
               SELECT execution_id, node_id FROM step WHERE status = 'queued' AND run_at <= now()
               ORDER BY run_at LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING execution_id, node_id, attempt",
        )
        .bind(self.lease.as_secs_f64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((execution, node, attempt)) = claimed else {
            return Ok(None);
        };
        sqlx::query("INSERT INTO step_attempt (execution_id, node_id, attempt) VALUES ($1, $2, $3)")
            .bind(execution)
            .bind(&node)
            .bind(attempt)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(Claim {
            execution,
            node,
            attempt,
        }))
    }

    async fn execute(&self, claim: Claim) -> Result<(), Stop> {
        let Claim {
            execution,
            node,
            attempt,
        } = &claim;
        let mut connection = self.db.acquire().await?;
        let Some(state) = State::load(&mut connection, *execution).await? else {
            return Ok(());
        };
        drop(connection);
        let Some(kind) = state.definition.node(node).map(|n| &n.kind) else {
            return Ok(());
        };
        let scope = state.scope(node, kind);
        // A fault in one step must not end the worker, because then no other step would run either.
        let result = catch_unwind(AssertUnwindSafe(|| run(kind, &scope))).unwrap_or_else(|_| {
            Err("The step failed because of an error in Squidfeet itself. See the server log.".into())
        });
        self.checkpoint()?;

        let mut tx = self.db.begin().await?;
        if lock_open_step(&mut tx, *execution, node, "running").await? != Some(*attempt) {
            tracing::warn!(%execution, node, attempt, "a late result was discarded");
            return Ok(());
        }
        sqlx::query(
            "UPDATE step SET input = $3, lease_until = NULL WHERE execution_id = $1 AND node_id = $2",
        )
        .bind(execution)
        .bind(node)
        .bind(&scope["input"])
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE step_attempt SET outcome = $4, finished_at = now()
             WHERE execution_id = $1 AND node_id = $2 AND attempt = $3",
        )
        .bind(execution)
        .bind(node)
        .bind(attempt)
        .bind(if result.is_ok() { "completed" } else { "failed" })
        .execute(&mut *tx)
        .await?;
        match result {
            Ok(Outcome::Done { output, data }) => {
                settle(
                    &mut tx,
                    *execution,
                    node,
                    Ending::Completed {
                        output: output.into(),
                        data: Some(data),
                    },
                )
                .await?;
            }
            Ok(Outcome::Sleep { duration, data }) => {
                wait(&mut tx, *execution, node, data, Some(duration), None).await?;
            }
            Ok(Outcome::Ask { message, data }) => {
                wait(&mut tx, *execution, node, data, None, Some(message)).await?
            }
            Err(error) => settle(&mut tx, *execution, node, Ending::Failed(error)).await?,
        }
        self.checkpoint()?;
        tx.commit().await?;
        self.wake.notify_waiters();
        self.checkpoint()?;
        Ok(())
    }
}

/// Everything known about a run.
struct State {
    definition: Definition,
    progress: HashMap<String, Progress>,
    outputs: Map<String, Value>,
}

impl State {
    /// Returns nothing if the run was deleted.
    async fn load(db: &mut PgConnection, execution: Uuid) -> sqlx::Result<Option<Self>> {
        let definition: Option<sqlx::types::Json<Definition>> = sqlx::query_scalar(
            "SELECT v.definition FROM execution e JOIN workflow_version v ON v.id = e.version_id WHERE e.id = $1",
        )
        .bind(execution)
        .fetch_optional(&mut *db)
        .await?;
        let Some(sqlx::types::Json(definition)) = definition else {
            return Ok(None);
        };
        let steps: Vec<(String, String, Option<String>, Option<Value>)> =
            sqlx::query_as("SELECT node_id, status, output_name, output FROM step WHERE execution_id = $1")
                .bind(execution)
                .fetch_all(db)
                .await?;
        let mut state = Self {
            definition,
            progress: HashMap::new(),
            outputs: Map::new(),
        };
        for (node, status, output_name, output) in steps {
            let progress = match (status.as_str(), output_name) {
                ("succeeded", Some(name)) => {
                    state.outputs.insert(node.clone(), output.unwrap_or(Value::Null));
                    Progress::Done(name)
                }
                ("skipped", _) => Progress::Skipped,
                _ => Progress::Open,
            };
            state.progress.insert(node, progress);
        }
        Ok(Some(state))
    }

    /// The names that expressions of this step can use.
    fn scope(&self, node: &str, kind: &Kind) -> Map<String, Value> {
        let output = |id: &str| self.outputs.get(id).cloned().unwrap_or(Value::Null);
        let sources = live_sources(&self.definition, &self.progress, node);
        let input = match kind {
            // A join has several inputs, so it names them by step.
            Kind::Join {} => sources
                .iter()
                .map(|id| ((*id).to_owned(), output(id)))
                .collect::<Map<_, _>>()
                .into(),
            _ => sources.first().map_or(Value::Null, |id| output(id)),
        };
        let trigger = self.definition.trigger().map_or(Value::Null, |n| output(&n.id));
        Map::from_iter([
            ("input".into(), input),
            ("trigger".into(), trigger),
            ("steps".into(), Value::Object(self.outputs.clone())),
        ])
    }
}

/// Locks the run and returns the attempt number of the step, if both are still in the expected state.
pub async fn lock_open_step(
    db: &mut PgConnection,
    execution: Uuid,
    node: &str,
    status: &str,
) -> sqlx::Result<Option<i32>> {
    let running: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM execution WHERE id = $1 AND status = 'running' FOR UPDATE")
            .bind(execution)
            .fetch_optional(&mut *db)
            .await?;
    if running.is_none() {
        return Ok(None);
    }
    sqlx::query_scalar(
        "SELECT attempt FROM step WHERE execution_id = $1 AND node_id = $2 AND status = $3 FOR UPDATE",
    )
    .bind(execution)
    .bind(node)
    .bind(status)
    .fetch_optional(db)
    .await
}

async fn wait(
    db: &mut PgConnection,
    execution: Uuid,
    node: &str,
    data: Value,
    duration: Option<Duration>,
    question: Option<String>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE step SET status = 'waiting', output = $3, run_at = now() + make_interval(secs => $4), question = $5
         WHERE execution_id = $1 AND node_id = $2",
    )
    .bind(execution)
    .bind(node)
    .bind(data)
    .bind(duration.map(|d| d.as_secs_f64()))
    .bind(question)
    .execute(db)
    .await?;
    Ok(())
}

/// Ends a step and queues what follows, inside the caller's transaction. The caller holds the lock on the run.
pub async fn settle(db: &mut PgConnection, execution: Uuid, node: &str, ending: Ending) -> sqlx::Result<()> {
    let (output, data) = match ending {
        Ending::Completed { output, data } => (output, data),
        Ending::Failed(error) => {
            sqlx::query(
                "UPDATE step SET status = 'failed', error = $3, finished_at = now(), lease_until = NULL
                 WHERE execution_id = $1 AND node_id = $2",
            )
            .bind(execution)
            .bind(node)
            .bind(error)
            .execute(&mut *db)
            .await?;
            sqlx::query(
                "UPDATE step SET status = 'cancelled', finished_at = now(), lease_until = NULL
                 WHERE execution_id = $1 AND status IN ('queued', 'running', 'waiting')",
            )
            .bind(execution)
            .execute(&mut *db)
            .await?;
            return finish(db, execution, "failed").await;
        }
    };
    // A waiting step has already stored its data.
    sqlx::query(
        "UPDATE step SET status = 'succeeded', output_name = $3, output = coalesce($4, output), finished_at = now(),
                         lease_until = NULL
         WHERE execution_id = $1 AND node_id = $2",
    )
    .bind(execution)
    .bind(node)
    .bind(output)
    .bind(data)
    .execute(&mut *db)
    .await?;

    let Some(state) = State::load(db, execution).await? else {
        return Ok(());
    };
    let next = advance(&state.definition, &state.progress);
    sqlx::query(
        "INSERT INTO step (execution_id, node_id, status) SELECT $1, node, 'queued' FROM unnest($2::text[]) node",
    )
    .bind(execution)
    .bind(&next.ready)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO step (execution_id, node_id, status, finished_at)
         SELECT $1, node, 'skipped', now() FROM unnest($2::text[]) node",
    )
    .bind(execution)
    .bind(&next.skipped)
    .execute(&mut *db)
    .await?;
    let still_open = state.progress.values().any(|p| *p == Progress::Open);
    if next.ready.is_empty() && !still_open {
        finish(db, execution, "succeeded").await
    } else {
        Ok(())
    }
}

async fn finish(db: &mut PgConnection, execution: Uuid, status: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE execution SET status = $2, finished_at = now() WHERE id = $1")
        .bind(execution)
        .bind(status)
        .execute(db)
        .await?;
    Ok(())
}

/// Freezes the definition if it changed since the last run, and queues the start step.
pub async fn start(db: &mut PgConnection, workflow: Uuid, definition: &Definition) -> sqlx::Result<Uuid> {
    let definition_json = json!(definition);
    let latest: Option<(Uuid, i32, bool)> = sqlx::query_as(
        "SELECT id, number, definition = $2 FROM workflow_version WHERE workflow_id = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(workflow)
    .bind(&definition_json)
    .fetch_optional(&mut *db)
    .await?;
    let version: Uuid = match latest {
        Some((id, _, true)) => id,
        other => sqlx::query_scalar(
            "INSERT INTO workflow_version (workflow_id, number, definition) VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(workflow)
        .bind(other.map_or(1, |(_, number, _)| number + 1))
        .bind(&definition_json)
        .fetch_one(&mut *db)
        .await?,
    };
    let execution: Uuid =
        sqlx::query_scalar("INSERT INTO execution (workflow_id, version_id) VALUES ($1, $2) RETURNING id")
            .bind(workflow)
            .bind(version)
            .fetch_one(&mut *db)
            .await?;
    let trigger = definition.trigger().map(|n| n.id.as_str());
    sqlx::query("INSERT INTO step (execution_id, node_id, status) VALUES ($1, $2, 'queued')")
        .bind(execution)
        .bind(trigger)
        .execute(db)
        .await?;
    Ok(execution)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker that was only slow comes back after another one has taken over its step.
    #[sqlx::test]
    async fn a_late_result_is_discarded(db: PgPool) {
        let definition: Definition = serde_json::from_value(json!({ "schemaVersion": 1, "edges": [], "nodes": [{
            "id": "start", "name": "", "type": "manual", "config": { "input": 1 }, "position": { "x": 0, "y": 0 },
        }]}))
        .unwrap();
        let workflow: Uuid =
            sqlx::query_scalar("INSERT INTO workflow (name, draft) VALUES ('w', '{}') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        start(&mut db.acquire().await.unwrap(), workflow, &definition)
            .await
            .unwrap();

        let slow = Worker::new(db.clone(), Arc::default());
        let claim = slow.claim().await.unwrap().unwrap();
        sqlx::query("UPDATE step SET lease_until = now() - interval '1 second'")
            .execute(&db)
            .await
            .unwrap();
        let fast = slow.clone();
        fast.recover().await.unwrap();
        let second = fast.claim().await.unwrap().unwrap();
        assert_eq!(second.attempt, 2);
        slow.execute(claim).await.unwrap();
        let status = "SELECT status FROM step";
        assert_eq!(
            sqlx::query_scalar::<_, String>(status)
                .fetch_one(&db)
                .await
                .unwrap(),
            "running"
        );
        fast.execute(second).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(status)
                .fetch_one(&db)
                .await
                .unwrap(),
            "succeeded"
        );
        let outcomes = "SELECT string_agg(outcome, ',' ORDER BY attempt) FROM step_attempt";
        assert_eq!(
            sqlx::query_scalar::<_, String>(outcomes)
                .fetch_one(&db)
                .await
                .unwrap(),
            "interrupted,completed"
        );
    }
}
