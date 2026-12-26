//! Loops: each item is a run of its own, below the run with the loop step.
//!
//! While the loop step waits, its output is the list. When an item ends, a worker takes notice of it in a
//! new transaction, which starts the next item or ends the loop. An item never locks the run above it.

use std::collections::HashMap;

use engine::{
    definition::{Definition, Kind},
    schedule::{Progress, advance},
    step::check_storable,
};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::worker::{Ending, lock_open_step, queue, settle};

/// The items of all loops in one run, so that loops inside loops cannot fill the disk.
const MAX_ITEMS_OF_RUN: i64 = 10_000;

/// A loop with an item that has ended and was not noticed yet. Workers ask this before every step.
pub async fn ended_item(db: &PgPool) -> sqlx::Result<Option<(Uuid, String)>> {
    sqlx::query_as(
        "SELECT parent_id, parent_node FROM execution
         WHERE parent_id IS NOT NULL AND status <> 'running' AND NOT accounted ORDER BY finished_at LIMIT 1",
    )
    .fetch_optional(db)
    .await
}

/// Takes notice of all items of one loop that have ended.
pub async fn after_items(db: &mut PgConnection, execution: Uuid, node: &str) -> sqlx::Result<()> {
    // The run may have ended meanwhile. The items then only need to be marked.
    let waiting = lock_open_step(db, execution, node, "waiting").await?;
    sqlx::query(
        "UPDATE execution SET accounted = true
         WHERE parent_id = $1 AND parent_node = $2 AND status <> 'running' AND NOT accounted",
    )
    .bind(execution)
    .bind(node)
    .execute(&mut *db)
    .await?;
    if waiting.is_some() {
        continue_loop(db, execution, node).await?;
    }
    Ok(())
}

/// Starts as many items as may be open, or ends the loop. The caller holds the locks on the run and on its
/// step, which is waiting.
pub async fn continue_loop(db: &mut PgConnection, execution: Uuid, node: &str) -> sqlx::Result<()> {
    let run: (Uuid, Uuid, Uuid, sqlx::types::Json<Definition>) = sqlx::query_as(
        "SELECT e.workflow_id, e.version_id, coalesce(e.root_id, e.id), v.definition
         FROM execution e JOIN workflow_version v ON v.id = e.version_id WHERE e.id = $1",
    )
    .bind(execution)
    .fetch_one(&mut *db)
    .await?;
    let (workflow, version, root, sqlx::types::Json(definition)) = run;
    let Some(Kind::Loop { parallel, .. }) = definition.node(node).map(|n| &n.kind) else {
        return Ok(());
    };
    let (items, started, open): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT jsonb_array_length(output) FROM step WHERE execution_id = $1 AND node_id = $2)::bigint,
                count(*), count(*) FILTER (WHERE status = 'running')
         FROM execution WHERE parent_id = $1 AND parent_node = $2",
    )
    .bind(execution)
    .bind(node)
    .fetch_one(&mut *db)
    .await?;

    let failed: Option<(i32, String, Option<String>)> = sqlx::query_as(
        "SELECT e.item_index, e.status,
                (SELECT s.error FROM step s WHERE s.execution_id = e.id AND s.status = 'failed' LIMIT 1)
         FROM execution e WHERE e.parent_id = $1 AND e.parent_node = $2 AND e.status IN ('failed', 'cancelled')
         ORDER BY e.finished_at, e.item_index LIMIT 1",
    )
    .bind(execution)
    .bind(node)
    .fetch_optional(&mut *db)
    .await?;
    if let Some((index, status, error)) = failed {
        end_items(db, execution, Some(node)).await?;
        let reason = error
            .filter(|_| status == "failed")
            .unwrap_or_else(|| "It was stopped.".into());
        let error = format!("Item {} of {items}: {reason}", index + 1);
        return settle(db, execution, node, Ending::failed(error)).await;
    }

    let part = definition.level(Some(node));
    if started == items && open == 0 {
        let ending = match results(db, execution, node, &part.ends(), items).await? {
            Ok(data) => Ending::Completed {
                output: "main".into(),
                data: Some(data),
            },
            Err(problem) => Ending::failed(problem),
        };
        return settle(db, execution, node, ending).await;
    }
    if started == 0 {
        let others: i64 = sqlx::query_scalar("SELECT count(*) FROM execution WHERE root_id = $1")
            .bind(root)
            .fetch_one(&mut *db)
            .await?;
        if others + items > MAX_ITEMS_OF_RUN {
            let error =
                format!("All loops of a run together can go through at most {MAX_ITEMS_OF_RUN} items.");
            return settle(db, execution, node, Ending::failed(error)).await;
        }
    }

    let progress = HashMap::from([(node.to_owned(), Progress::Done("each".into()))]);
    let first = advance(&part, &progress);
    let end = items.min(started + i64::from(*parallel) - open);
    for index in started..end {
        let item: Uuid = sqlx::query_scalar(
            "INSERT INTO execution (workflow_id, version_id, trigger, trigger_data, parent_id, parent_node, item_index, root_id)
             SELECT $1, $2, 'loop', output -> $5, $3, $4, $5, $6 FROM step WHERE execution_id = $3 AND node_id = $4
             RETURNING id",
        )
        .bind(workflow)
        .bind(version)
        .bind(execution)
        .bind(node)
        .bind(i32::try_from(index).unwrap_or(i32::MAX))
        .bind(root)
        .fetch_one(&mut *db)
        .await?;
        queue(db, item, &first).await?;
    }
    Ok(())
}

/// The output of a loop: for each item, what the last step gave. Several last steps are named by their ID.
/// An item whose way ended earlier has no result.
async fn results(
    db: &mut PgConnection,
    execution: Uuid,
    node: &str,
    ends: &[&str],
    items: i64,
) -> sqlx::Result<Result<Value, String>> {
    let found: Vec<(i32, String, Value)> = sqlx::query_as(
        "SELECT e.item_index, s.node_id, s.output FROM execution e JOIN step s ON s.execution_id = e.id
         WHERE e.parent_id = $1 AND e.parent_node = $2 AND s.status = 'succeeded' AND s.node_id = ANY($3)",
    )
    .bind(execution)
    .bind(node)
    .bind(ends)
    .fetch_all(db)
    .await?;
    let mut results = vec![Value::Null; usize::try_from(items).unwrap_or(0)];
    for (index, id, output) in found {
        let Some(place) = usize::try_from(index).ok().and_then(|i| results.get_mut(i)) else {
            continue;
        };
        if ends.len() == 1 {
            *place = output;
        } else {
            place[id] = output;
        }
    }
    let data = json!({ "count": items, "results": results });
    Ok(match check_storable(&data) {
        Ok(()) => Ok(data),
        Err(_) => Err(
            "The results of all items together are larger than 1 MB. Let the last step in the loop pass on less."
                .into(),
        ),
    })
}

/// Stops the open items of the loops in this run, or of one of them, level by level. The run is locked, and a
/// locked run cannot get new items, so none is missed.
pub async fn end_items(db: &mut PgConnection, execution: Uuid, node: Option<&str>) -> sqlx::Result<()> {
    let mut level = vec![execution];
    let mut node = node;
    loop {
        level = sqlx::query_scalar(
            "SELECT id FROM execution WHERE parent_id = ANY($1) AND ($2::text IS NULL OR parent_node = $2)
             AND status = 'running' ORDER BY id FOR UPDATE",
        )
        .bind(&level)
        .bind(node.take())
        .fetch_all(&mut *db)
        .await?;
        if level.is_empty() {
            return Ok(());
        }
        close(db, &level, "cancelled").await?;
    }
}

/// Locks all open runs of a workflow, from the outside to the inside, so that nothing works on them while the
/// workflow is deleted. The caller holds the lock on the workflow, so no run starts.
pub async fn lock_runs(db: &mut PgConnection, workflow: Uuid) -> sqlx::Result<()> {
    let mut locked = 0;
    loop {
        // An item starts later than the run above it.
        let runs = sqlx::query(
            "SELECT 1 FROM execution WHERE workflow_id = $1 AND status = 'running' ORDER BY started_at, id FOR UPDATE",
        )
        .bind(workflow)
        .fetch_all(&mut *db)
        .await?
        .len();
        // While this waited for a lock, its owner may have started more items.
        if runs <= locked {
            return Ok(());
        }
        locked = runs;
    }
}

/// Ends the runs and all their steps that are still open.
pub async fn close(db: &mut PgConnection, runs: &[Uuid], status: &str) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE step SET status = 'cancelled', finished_at = now(), lease_until = NULL, at_risk = false
         WHERE execution_id = ANY($1) AND status IN ('queued', 'running', 'waiting', 'uncertain')",
    )
    .bind(runs)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE step_attempt SET outcome = 'cancelled', finished_at = now()
         WHERE execution_id = ANY($1) AND outcome IS NULL",
    )
    .bind(runs)
    .execute(&mut *db)
    .await?;
    sqlx::query("UPDATE execution SET status = $2, finished_at = now() WHERE id = ANY($1)")
        .bind(runs)
        .bind(status)
        .execute(db)
        .await?;
    Ok(())
}
