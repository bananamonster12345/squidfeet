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
    definition::{Definition, Kind, Node},
    schedule::{Advance, Progress, advance, live_sources},
    step::{Outcome, Request, ToolCall, has_null_character, run},
};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::{
    credentials::{self, Login},
    http::{Delivery, Failure, Http},
    loops, mcp_client, triggers,
    vault::Vault,
};

/// A step that was interrupted this often probably causes the crashes itself.
const MAX_INTERRUPTIONS: i64 = 5;

#[derive(Clone)]
pub struct Worker {
    db: PgPool,
    lease: Duration,
    wake: Arc<Notify>,
    http: Http,
    vault: Vault,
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
    Completed {
        output: String,
        data: Option<Value>,
    },
    /// With the answer of the other side, if there was one.
    Failed {
        error: String,
        response: Value,
    },
}

impl Ending {
    pub fn failed(error: impl Into<String>) -> Self {
        Self::Failed {
            error: error.into(),
            response: Value::Null,
        }
    }
}

struct Claim {
    execution: Uuid,
    node: String,
    attempt: i32,
}

impl Worker {
    pub fn new(db: PgPool, wake: Arc<Notify>, http: Http, vault: Vault) -> Self {
        Self {
            db,
            lease: Duration::from_secs(30),
            wake,
            http,
            vault,
            kill_after: None,
        }
    }

    /// A worker that disappears at its `checkpoint`-th opportunity. Its leases end at once.
    pub fn doomed(db: PgPool, http: Http, vault: Vault, checkpoint: i64) -> Self {
        let kill_after = Some(Arc::new(AtomicI64::new(checkpoint)));
        Self {
            lease: Duration::ZERO,
            kill_after,
            ..Self::new(db, Arc::default(), http, vault)
        }
    }

    fn checkpoint(&self) -> Result<(), Stop> {
        match &self.kill_after {
            Some(left) if left.fetch_sub(1, Ordering::SeqCst) <= 0 => Err(Stop::Killed),
            _ => Ok(()),
        }
    }

    fn checkpoint_if(&self, worked: bool) -> Result<(), Stop> {
        if worked { self.checkpoint() } else { Ok(()) }
    }

    /// Runs queued steps. Several of these can work at the same time.
    pub async fn run_forever(self) {
        loop {
            // Listen before looking, or a step that becomes due in between would go unnoticed.
            let mut news = std::pin::pin!(self.wake.notified());
            news.as_mut().enable();
            match self.run_step().await {
                Ok(true) => {}
                // The timeout is a safety net. The keeper reports everything that becomes due.
                Ok(false) => drop(tokio::time::timeout(Duration::from_secs(5), news).await),
                Err(err) => {
                    tracing::error!(?err, "the worker could not continue, trying again");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    /// Looks after everything that depends on time: leases, delays, repetitions and schedules.
    pub async fn keep_forever(self) {
        loop {
            match self.keep().await {
                Ok(true) => {}
                Ok(false) => tokio::time::sleep(Duration::from_millis(500)).await,
                Err(err) => {
                    tracing::error!(?err, "the keeper could not continue, trying again");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    /// Does one piece of work of either kind. Returns false if nothing was due.
    pub async fn run_one(&self) -> Result<bool, Stop> {
        Ok(self.keep().await? || self.run_step().await?)
    }

    async fn keep(&self) -> Result<bool, Stop> {
        self.recover().await?;
        if self.end_delay().await? || self.start_scheduled().await? {
            return Ok(true);
        }
        let due = "SELECT EXISTS (SELECT FROM step WHERE status = 'queued' AND run_at <= now())
            OR EXISTS (SELECT FROM execution WHERE parent_id IS NOT NULL AND status <> 'running' AND NOT accounted)";
        if sqlx::query_scalar(due).fetch_one(&self.db).await? {
            self.wake.notify_waiters();
        }
        Ok(false)
    }

    async fn end_items(&self) -> Result<bool, Stop> {
        let Some((execution, node)) = loops::ended_item(&self.db).await? else {
            return Ok(false);
        };
        let mut tx = self.db.begin().await?;
        loops::after_items(&mut tx, execution, &node).await?;
        self.checkpoint()?;
        tx.commit().await?;
        self.wake.notify_waiters();
        self.checkpoint()?;
        Ok(true)
    }

    async fn run_step(&self) -> Result<bool, Stop> {
        if self.end_items().await? {
            return Ok(true);
        }
        let Some(claim) = self.claim().await? else {
            return Ok(false);
        };
        self.checkpoint()?;
        self.execute(claim).await?;
        Ok(true)
    }

    async fn start_scheduled(&self) -> Result<bool, Stop> {
        let mut tx = self.db.begin().await?;
        let started = triggers::start_scheduled(&mut tx).await?;
        self.checkpoint_if(started)?;
        tx.commit().await?;
        self.checkpoint_if(started)?;
        Ok(started)
    }

    /// Takes over the steps of dead workers.
    async fn recover(&self) -> Result<(), Stop> {
        // Locked rows belong to a transaction that is about to change them. Waiting could be a deadlock.
        let lost: Vec<(Uuid, String, i32, String)> = sqlx::query_as(
            "WITH lost AS (
               UPDATE step SET status = CASE WHEN at_risk THEN 'uncertain' ELSE 'queued' END, at_risk = false,
                               error = CASE WHEN at_risk THEN $1 END, run_at = now(), lease_until = NULL
               WHERE (execution_id, node_id) IN (
                 SELECT execution_id, node_id FROM step WHERE status = 'running' AND lease_until < now()
                 FOR UPDATE SKIP LOCKED)
               RETURNING execution_id, node_id, attempt, status)
             UPDATE step_attempt a SET outcome = CASE lost.status WHEN 'queued' THEN 'interrupted' ELSE 'uncertain' END,
                                       finished_at = now()
             FROM lost WHERE (a.execution_id, a.node_id, a.attempt) = (lost.execution_id, lost.node_id, lost.attempt)
             RETURNING a.execution_id, a.node_id, a.attempt, lost.status",
        )
        .bind("The server stopped while the request was on its way. It may or may not have arrived.")
        .fetch_all(&self.db)
        .await?;
        for (execution, node, attempt, status) in lost {
            tracing::warn!(%execution, node, attempt, status, "a step was interrupted");
            let mut tx = self.db.begin().await?;
            if lock_open_step(&mut tx, execution, &node, "queued").await? == Some(attempt)
                && attempts(&mut tx, execution, &node, "interrupted").await? >= MAX_INTERRUPTIONS
            {
                let error = format!("The step was interrupted {MAX_INTERRUPTIONS} times, so it was stopped.");
                settle(&mut tx, execution, &node, Ending::failed(error)).await?;
            }
            tx.commit().await?;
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
        let Some(step) = state.definition.node(node) else {
            return Ok(());
        };
        let scope = state.scope(node, &step.kind);
        // A fault in one step must not end the worker, because then no other step would run either.
        let result = catch_unwind(AssertUnwindSafe(|| run(&step.kind, &scope))).unwrap_or_else(|_| {
            Err("The step failed because of an error in Squidfeet itself. See the server log.".into())
        });
        self.checkpoint()?;

        let result = match result {
            Ok(Outcome::Send(request)) => {
                match self.exchange(&claim, step, Outgoing::Request(request)).await? {
                    Some(answer) => answer,
                    None => return Ok(()),
                }
            }
            Ok(Outcome::Call(call)) => match self.exchange(&claim, step, Outgoing::Call(call)).await? {
                Some(answer) => answer,
                None => return Ok(()),
            },
            Ok(other) => Ok(Done::Outcome(other)),
            Err(error) => Err((None, Failure::permanent(error))),
        };

        let mut tx = self.db.begin().await?;
        if lock_open_step(&mut tx, *execution, node, "running").await? != Some(*attempt) {
            tracing::warn!(%execution, node, attempt, "a late result was discarded");
            return Ok(());
        }
        sqlx::query(
            "UPDATE step SET input = $3, lease_until = NULL, at_risk = false WHERE execution_id = $1 AND node_id = $2",
        )
        .bind(execution)
        .bind(node)
        .bind(&scope["input"])
        .execute(&mut *tx)
        .await?;
        let main = |data| Ending::Completed {
            output: "main".into(),
            data: Some(data),
        };
        match result {
            Ok(done) => {
                end_attempt(&mut tx, &claim, "completed", None).await?;
                match done {
                    Done::Data(data) => settle(&mut tx, *execution, node, main(data)).await?,
                    Done::Outcome(Outcome::Done { output, data }) => {
                        let ending = Ending::Completed {
                            output: output.into(),
                            data: Some(data),
                        };
                        settle(&mut tx, *execution, node, ending).await?;
                    }
                    Done::Outcome(Outcome::Sleep { duration, data }) => {
                        wait(&mut tx, *execution, node, data, Some(duration), None).await?;
                    }
                    Done::Outcome(Outcome::Ask { message, data }) => {
                        wait(&mut tx, *execution, node, data, None, Some(message)).await?;
                    }
                    Done::Outcome(Outcome::Repeat(items)) => {
                        wait(&mut tx, *execution, node, items.into(), None, None).await?;
                        loops::continue_loop(&mut tx, *execution, node).await?;
                    }
                    Done::Outcome(Outcome::Send(_) | Outcome::Call(_)) => {
                        unreachable!("requests were sent above")
                    }
                }
            }
            Err((Some(false), failure)) if failure.delivery == Delivery::Unknown => {
                end_attempt(&mut tx, &claim, "uncertain", Some(&failure.message)).await?;
                let error = format!("{} The request may or may not have arrived.", failure.message);
                sqlx::query("UPDATE step SET status = 'uncertain', error = $3 WHERE execution_id = $1 AND node_id = $2")
                    .bind(execution)
                    .bind(node)
                    .bind(clean(&error))
                    .execute(&mut *tx)
                    .await?;
            }
            Err((repeatable, failure)) => {
                end_attempt(&mut tx, &claim, "failed", Some(&failure.message)).await?;
                let failures = attempts(&mut tx, *execution, node, "failed").await?;
                if failure.can_retry(repeatable == Some(true)) && failures < i64::from(step.policy.attempts) {
                    let pause = step.policy.pause(u32::try_from(failures).unwrap_or(u32::MAX));
                    // The service may ask for more time, but at most one hour is given.
                    let pause = pause.max(failure.retry_after.unwrap_or(0).min(3600));
                    sqlx::query(
                        "UPDATE step SET status = 'queued', run_at = now() + make_interval(secs => $3), error = $4
                         WHERE execution_id = $1 AND node_id = $2",
                    )
                    .bind(execution)
                    .bind(node)
                    .bind(pause as f64)
                    .bind(clean(&failure.message))
                    .execute(&mut *tx)
                    .await?;
                } else {
                    let ending = Ending::Failed {
                        error: failure.message,
                        response: failure.response,
                    };
                    settle(&mut tx, *execution, node, ending).await?;
                }
            }
        }
        self.checkpoint()?;
        tx.commit().await?;
        self.wake.notify_waiters();
        self.checkpoint()?;
        Ok(())
    }

    /// Talks to another service, once. Returns nothing if the step no longer belongs to this worker.
    /// The answer comes with whether asking again does no harm.
    async fn exchange(
        &self,
        claim: &Claim,
        step: &Node,
        what: Outgoing,
    ) -> Result<Option<Result<Done, (Option<bool>, Failure)>>, Stop> {
        let limit = Duration::from_secs(step.policy.timeout_seconds);
        let (url, credential, repeatable) = match &what {
            Outgoing::Request(r) => (&r.url, r.credential.as_deref(), r.repeatable),
            Outgoing::Call(c) => (&c.url, c.credential.as_deref(), c.repeatable),
        };
        let login = self.login(claim.execution, credential, url).await?;
        let name = login
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|l| l.name.as_str());
        let trace = describe(&what, name);
        let at_risk = login.is_ok() && !repeatable;
        if !self.announce(claim, limit, at_risk, &trace).await? {
            return Ok(None);
        }
        self.checkpoint()?;
        let answer = match (&login, &what) {
            (Ok(login), Outgoing::Request(request)) => {
                let key = format!("{}-{}", claim.execution, claim.node);
                self.http.send(request, login.as_ref(), &key, limit).await
            }
            (Ok(login), Outgoing::Call(call)) => {
                mcp_client::call(&self.http, login.as_ref(), call, limit).await
            }
            (Err(_), _) => Err(login.err().expect("matched above")),
        };
        self.checkpoint()?;
        Ok(Some(
            answer
                .map(Done::Data)
                .map_err(|failure| (Some(repeatable), failure)),
        ))
    }

    /// Records that a request is about to be sent, and extends the lease beyond the time limit. Returns
    /// false if the step no longer belongs to this worker, for example because the run was stopped.
    async fn announce(
        &self,
        claim: &Claim,
        limit: Duration,
        at_risk: bool,
        request: &Value,
    ) -> Result<bool, Stop> {
        let lease = if self.kill_after.is_some() {
            self.lease
        } else {
            limit + Duration::from_secs(15)
        };
        let changed = sqlx::query(
            "WITH mine AS (
               UPDATE step SET lease_until = now() + make_interval(secs => $4), at_risk = $5
               WHERE execution_id = $1 AND node_id = $2 AND attempt = $3 AND status = 'running'
               RETURNING execution_id, node_id, attempt)
             UPDATE step_attempt a SET request = $6 FROM mine m
             WHERE (a.execution_id, a.node_id, a.attempt) = (m.execution_id, m.node_id, m.attempt)",
        )
        .bind(claim.execution)
        .bind(&claim.node)
        .bind(claim.attempt)
        .bind(lease.as_secs_f64())
        .bind(at_risk)
        .bind(request)
        .execute(&self.db)
        .await?;
        Ok(changed.rows_affected() == 1)
    }

    /// The credential of a request, or the reason why it must not be used.
    async fn login(
        &self,
        execution: Uuid,
        credential: Option<&str>,
        url: &str,
    ) -> Result<Result<Option<Login>, Failure>, Stop> {
        let Some(id) = credential else {
            return Ok(Ok(None));
        };
        Ok(match self.http.check_address(url) {
            Ok(url) => credentials::open(&self.db, &self.vault, execution, id, &url)
                .await?
                .map(Some),
            Err(refused) => Err(refused),
        })
    }
}

enum Outgoing {
    Request(Request),
    Call(ToolCall),
}

/// What the run shows about a request. A long body is cut, because the steps before it hold the data.
fn describe(what: &Outgoing, credential: Option<&str>) -> Value {
    let cut = |text: String| match text.char_indices().nth(10_000) {
        Some((end, _)) => format!("{}… (cut)", clean(&text[..end])),
        None => clean(&text),
    };
    match what {
        Outgoing::Request(request) => {
            let body = request
                .body
                .as_ref()
                .map(|body| cut(body.as_str().map_or_else(|| body.to_string(), str::to_owned)));
            let headers: Vec<Value> = request
                .headers
                .iter()
                .map(|(name, value)| json!({ "name": clean(name), "value": clean(value) }))
                .collect();
            json!({
                "method": request.method.name(), "url": clean(&request.url), "headers": headers,
                "body": body, "credential": credential,
            })
        }
        Outgoing::Call(call) => json!({
            "tool": clean(&call.tool), "method": "POST", "url": clean(&call.url), "headers": [],
            "body": cut(call.arguments.to_string()), "credential": credential,
        }),
    }
}

/// What a step produced.
enum Done {
    Outcome(Outcome),
    Data(Value),
}

/// Text from other servers can contain a character that PostgreSQL refuses.
fn clean(text: &str) -> String {
    text.replace('\0', "")
}

async fn end_attempt(
    db: &mut PgConnection,
    claim: &Claim,
    outcome: &str,
    error: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE step_attempt SET outcome = $4, error = $5, finished_at = now()
         WHERE execution_id = $1 AND node_id = $2 AND attempt = $3",
    )
    .bind(claim.execution)
    .bind(&claim.node)
    .bind(claim.attempt)
    .bind(outcome)
    .bind(error.map(clean))
    .execute(db)
    .await?;
    Ok(())
}

async fn attempts(db: &mut PgConnection, execution: Uuid, node: &str, outcome: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM step_attempt WHERE execution_id = $1 AND node_id = $2 AND outcome = $3",
    )
    .bind(execution)
    .bind(node)
    .bind(outcome)
    .fetch_one(db)
    .await
}

/// Everything known about a run.
struct State {
    /// Only the part that this run goes through.
    definition: Definition,
    progress: HashMap<String, Progress>,
    /// If this is an item of a loop, also the outputs of the runs around it.
    outputs: Map<String, Value>,
    trigger: Value,
    /// The item, its index and the number of items. Empty outside of loops.
    item: Value,
}

#[derive(sqlx::FromRow)]
struct Around {
    id: Uuid,
    trigger_data: Option<Value>,
    parent_id: Option<Uuid>,
    parent_node: Option<String>,
    item_index: Option<i32>,
    items: Option<i32>,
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
        // This run and the runs around it, from the outermost to this one.
        let runs: Vec<Around> = sqlx::query_as(
            "WITH RECURSIVE around AS (
               SELECT e.*, 0 AS depth FROM execution e WHERE e.id = $1
               UNION ALL
               SELECT e.*, a.depth + 1 FROM execution e JOIN around a ON e.id = a.parent_id)
             SELECT a.id, a.trigger_data, a.parent_id, a.parent_node, a.item_index,
                    (SELECT CASE s.status WHEN 'waiting' THEN jsonb_array_length(s.output) END FROM step s
                     WHERE s.execution_id = a.parent_id AND s.node_id = a.parent_node) AS items
             FROM around a ORDER BY a.depth DESC",
        )
        .bind(execution)
        .fetch_all(&mut *db)
        .await?;

        let of_loop = runs.last().and_then(|r| r.parent_node.clone());
        let mut state = Self {
            definition: definition.level(of_loop.as_deref()),
            progress: HashMap::new(),
            outputs: Map::new(),
            trigger: Value::Null,
            item: Value::Null,
        };
        for run in runs {
            let data = run.trigger_data.unwrap_or(Value::Null);
            if let Some(node) = run.parent_node.filter(|_| run.parent_id.is_some()) {
                state.item = json!({
                    "item": data, "index": run.item_index, "count": run.items, "outer": state.item,
                });
                state.outputs.insert(node, data);
            } else {
                state.trigger = data;
            }
            let steps: Vec<(String, String, Option<String>, Option<Value>)> = sqlx::query_as(
                "SELECT node_id, status, output_name, output FROM step WHERE execution_id = $1",
            )
            .bind(run.id)
            .fetch_all(&mut *db)
            .await?;
            for (node, status, output_name, output) in steps {
                let progress = match (status.as_str(), output_name) {
                    ("succeeded", Some(name)) => {
                        state.outputs.insert(node.clone(), output.unwrap_or(Value::Null));
                        Progress::Done(name)
                    }
                    ("skipped", _) => Progress::Skipped,
                    _ => Progress::Open,
                };
                if run.id == execution {
                    state.progress.insert(node, progress);
                }
            }
        }
        // What the start step passed on, as soon as it has run.
        if let Some(output) = definition.trigger().and_then(|n| state.outputs.get(&n.id)) {
            state.trigger = output.clone();
        }
        if let Some(node) = of_loop {
            state.progress.insert(node, Progress::Done("each".into()));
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
        let mut scope = Map::from_iter([
            ("input".into(), input),
            ("trigger".into(), self.trigger.clone()),
            ("steps".into(), Value::Object(self.outputs.clone())),
        ]);
        if !self.item.is_null() {
            scope.insert("loop".into(), self.item.clone());
        }
        scope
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
        Ending::Failed { error, response } => {
            let error = clean(&error);
            let input: Option<Value> = sqlx::query_scalar(
                "UPDATE step SET error = $3 WHERE execution_id = $1 AND node_id = $2 RETURNING input",
            )
            .bind(execution)
            .bind(node)
            .bind(&error)
            .fetch_one(&mut *db)
            .await?;
            let Some(state) = State::load(db, execution).await? else {
                return Ok(());
            };
            if state.definition.node(node).is_some_and(|n| n.has_output("error")) {
                let response = if has_null_character(&response) {
                    Value::Null
                } else {
                    response
                };
                (
                    "error".into(),
                    Some(json!({ "error": error, "input": input, "response": response })),
                )
            } else {
                sqlx::query(
                    "UPDATE step SET status = 'failed', finished_at = now(), lease_until = NULL
                     WHERE execution_id = $1 AND node_id = $2",
                )
                .bind(execution)
                .bind(node)
                .execute(&mut *db)
                .await?;
                return finish(db, execution, "failed").await;
            }
        }
    };
    // A waiting step has already stored its data.
    sqlx::query(
        "UPDATE step SET status = 'succeeded', output_name = $3, output = coalesce($4, output), finished_at = now(),
                         error = CASE WHEN $3 = 'error' THEN error END,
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
    queue(db, execution, &next).await?;
    let still_open = state.progress.values().any(|p| *p == Progress::Open);
    if next.ready.is_empty() && !still_open {
        finish(db, execution, "succeeded").await
    } else {
        Ok(())
    }
}

/// Adds the steps that were just decided. The caller holds the lock on the run, or has just created it.
pub async fn queue(db: &mut PgConnection, execution: Uuid, next: &Advance) -> sqlx::Result<()> {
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
    Ok(())
}

/// Ends the run and everything in it that is still open.
async fn finish(db: &mut PgConnection, execution: Uuid, status: &str) -> sqlx::Result<()> {
    loops::close(db, &[execution], status).await?;
    loops::end_items(db, execution, None).await
}

/// Stops a run. Returns false if it has already ended. A request that is on its way cannot be called back.
pub async fn cancel(db: &mut PgConnection, execution: Uuid) -> sqlx::Result<bool> {
    let open = sqlx::query("SELECT 1 FROM execution WHERE id = $1 AND status = 'running' FOR UPDATE")
        .bind(execution)
        .fetch_optional(&mut *db)
        .await?
        .is_some();
    if open {
        finish(db, execution, "cancelled").await?;
    }
    Ok(open)
}

/// Freezes the definition, unless it is the same as the last version. The caller holds the lock on the workflow.
pub async fn freeze(db: &mut PgConnection, workflow: Uuid, definition: &Definition) -> sqlx::Result<Uuid> {
    let definition = json!(definition);
    let latest: Option<(Uuid, i32, bool)> = sqlx::query_as(
        "SELECT id, number, definition = $2 FROM workflow_version WHERE workflow_id = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(workflow)
    .bind(&definition)
    .fetch_optional(&mut *db)
    .await?;
    match latest {
        Some((id, _, true)) => Ok(id),
        other => sqlx::query_scalar(
            "INSERT INTO workflow_version (workflow_id, number, definition) VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(workflow)
        .bind(other.map_or(1, |(_, number, _)| number + 1))
        .bind(&definition)
        .fetch_one(db)
        .await,
    }
}

/// More unfinished runs than this mean that a workflow starts faster than it ends, so no further one starts.
pub const MAX_OPEN_RUNS: i64 = 100;

/// Creates a run without steps. Returns nothing if too many runs are open.
pub async fn create(
    db: &mut PgConnection,
    workflow: Uuid,
    version: Uuid,
    trigger: &str,
    data: Option<Value>,
) -> sqlx::Result<Option<Uuid>> {
    let open: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM execution WHERE workflow_id = $1 AND status = 'running' AND parent_id IS NULL",
    )
    .bind(workflow)
    .fetch_one(&mut *db)
    .await?;
    if open >= MAX_OPEN_RUNS {
        return Ok(None);
    }
    sqlx::query_scalar(
        "INSERT INTO execution (workflow_id, version_id, trigger, trigger_data) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(workflow)
    .bind(version)
    .bind(trigger)
    .bind(data)
    .fetch_one(db)
    .await
    .map(Some)
}

/// Creates a run and queues its start step. Returns nothing if too many runs are open.
pub async fn start(
    db: &mut PgConnection,
    workflow: Uuid,
    version: Uuid,
    trigger: &str,
    data: Option<Value>,
) -> sqlx::Result<Option<Uuid>> {
    let Some(execution) = create(db, workflow, version, trigger, data).await? else {
        return Ok(None);
    };
    let definition: sqlx::types::Json<Definition> =
        sqlx::query_scalar("SELECT definition FROM workflow_version WHERE id = $1")
            .bind(version)
            .fetch_one(&mut *db)
            .await?;
    let first = Advance {
        ready: definition.trigger().map(|n| n.id.clone()).into_iter().collect(),
        skipped: Vec::new(),
    };
    queue(db, execution, &first).await?;
    Ok(Some(execution))
}

pub async fn delete_old_runs(db: &PgPool, days: u32) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM execution WHERE finished_at < now() - make_interval(days => $1) AND parent_id IS NULL",
    )
    .bind(i32::try_from(days).unwrap_or(i32::MAX))
    .execute(db)
    .await?;
    Ok(())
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
        let mut connection = db.acquire().await.unwrap();
        let version = freeze(&mut connection, workflow, &definition).await.unwrap();
        start(&mut connection, workflow, version, "manual", None)
            .await
            .unwrap()
            .unwrap();

        let slow = Worker::new(
            db.clone(),
            Arc::default(),
            Http::new("").unwrap(),
            Vault::from_hex(&"00".repeat(32)).unwrap(),
        );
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
