//! Tests of workflows and runs, including a simulated crash at every point of a run.

mod common;

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use common::Client;
use serde_json::{Value, json};
use sqlx::PgPool;
use squidfeet::worker::{Stop, Worker};

struct Api {
    client: Client,
    cookie: String,
}

impl Api {
    async fn new(db: PgPool) -> Self {
        let client = Client::with_owner(db).await;
        let cookie = client.signed_in().await;
        Self { client, cookie }
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let answer = self.client.call(method, path, &self.cookie, body).await;
        (answer.status, answer.json)
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, json) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {json}");
        json
    }

    /// Creates a workflow from `[id, type, config]` and `[from, output, to]` lists.
    async fn workflow(&self, nodes: Value, edges: Value) -> String {
        let id = self.ok("POST", "/api/workflows", json!({ "name": "Test" })).await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let body = json!({ "name": "Test", "revision": 1, "definition": definition(&nodes, &edges) });
        let saved = self.ok("PUT", &format!("/api/workflows/{id}"), body).await;
        assert_eq!(saved["problems"], json!([]));
        id
    }

    async fn start(&self, workflow: &str) -> String {
        let run = self
            .ok("POST", &format!("/api/workflows/{workflow}/runs"), Value::Null)
            .await;
        run["id"].as_str().unwrap().to_owned()
    }

    async fn run(&self, id: &str) -> Value {
        self.ok("GET", &format!("/api/runs/{id}"), Value::Null).await
    }

    async fn decide(&self, run: &str, node: &str, approve: bool, hash: &Value) -> (StatusCode, Value) {
        let body = json!({ "approve": approve, "contentHash": hash });
        self.call("POST", &format!("/api/runs/{run}/steps/{node}/decision"), body)
            .await
    }

    fn worker(&self) -> Worker {
        Worker::new(self.client.db.clone(), Arc::default())
    }

    /// Works until nothing is due.
    async fn drain(&self) {
        let worker = self.worker();
        while worker.run_one().await.unwrap() {}
    }
}

fn definition(nodes: &Value, edges: &Value) -> Value {
    let nodes: Vec<Value> = nodes
        .as_array()
        .unwrap()
        .iter()
        .map(|n| json!({ "id": n[0], "name": n[0], "type": n[1], "config": n[2], "position": { "x": 0.0, "y": 0.0 } }))
        .collect();
    let edges: Vec<Value> = edges
        .as_array()
        .unwrap()
        .iter()
        .map(|e| json!({ "from": e[0], "output": e[1], "to": e[2] }))
        .collect();
    json!({ "schemaVersion": 1, "nodes": nodes, "edges": edges })
}

fn step<'a>(run: &'a Value, node: &str) -> &'a Value {
    run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["nodeId"] == node)
        .unwrap_or(&Value::Null)
}

fn statuses(run: &Value) -> BTreeMap<String, String> {
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (text(&s["nodeId"]), text(&s["status"])))
        .collect()
}

/// Uses every type of step: two branches, one of them not taken, a join, a delay and an approval.
async fn full_workflow(api: &Api) -> String {
    api.workflow(
        json!([
            ["start", "manual", { "input": { "pay": [4000, 6000] } }],
            ["total", "set", { "fields": [{ "name": "sum", "value": "{{ input.pay | sum }}" }] }],
            ["high", "condition", { "test": "input.pay[1] > 5000" }],
            ["never", "set", { "fields": [] }],
            ["pause", "delay", { "seconds": 3600 }],
            ["both", "join", {}],
            ["ask", "approval", { "message": "Send {{ steps.total.sum }}?" }],
            ["sent", "set", { "fields": [{ "name": "text", "value": "Sent {{ input.total.sum }}" }] }],
            ["stopped", "set", { "fields": [] }],
        ]),
        json!([
            ["start", "main", "total"],
            ["start", "main", "high"],
            ["high", "true", "pause"],
            ["high", "false", "never"],
            ["total", "main", "both"],
            ["never", "main", "both"],
            ["pause", "main", "both"],
            ["both", "main", "ask"],
            ["ask", "approved", "sent"],
            ["ask", "rejected", "stopped"],
        ]),
    )
    .await
}

#[sqlx::test]
async fn a_run_takes_the_right_branches_and_records_everything(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = full_workflow(&api).await;
    let id = api.start(&workflow).await;
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "waiting");
    assert_eq!(step(&run, "pause")["status"], "waiting");
    assert_eq!(step(&run, "never")["status"], "skipped");
    assert_eq!(
        step(&run, "both"),
        &Value::Null,
        "the join must wait for the delay"
    );

    api.client
        .sql("UPDATE step SET run_at = now() WHERE node_id = 'pause'")
        .await;
    api.drain().await;
    let run = api.run(&id).await;
    let ask = step(&run, "ask");
    assert_eq!(
        (&ask["status"], &ask["question"]),
        (&json!("waiting"), &json!("Send 10000?"))
    );

    // A restart changes nothing, because the whole state is in the database.
    api.drain().await;
    assert_eq!(step(&api.run(&id).await, "ask"), ask);

    assert_eq!(
        api.decide(&id, "ask", true, &json!("other")).await.1["error"]["code"],
        "content_changed"
    );
    assert_eq!(
        api.decide(&id, "pause", true, &ask["contentHash"]).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api.decide(&id, "ask", true, &ask["contentHash"]).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api.decide(&id, "ask", false, &ask["contentHash"]).await.1["error"]["code"],
        "not_waiting"
    );
    api.drain().await;

    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "succeeded");
    assert_eq!(step(&run, "sent")["output"], json!({ "text": "Sent 10000" }));
    assert_eq!(step(&run, "stopped")["status"], "skipped");
    assert_eq!(step(&run, "ask")["decidedBy"], "owner");
    assert_eq!(
        step(&run, "both")["input"],
        json!({ "total": { "sum": 10000 }, "pause": { "pay": [4000, 6000] } })
    );
    let log = api
        .client
        .text("SELECT string_agg(action, ',' ORDER BY id) FROM audit_event WHERE id > 2")
        .await;
    assert_eq!(log, "workflow.created,run.started,approval.decided");
}

#[sqlx::test]
async fn an_approval_whose_content_was_changed_is_refused(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = full_workflow(&api).await;
    let id = api.start(&workflow).await;
    api.drain().await;
    api.client
        .sql("UPDATE step SET run_at = now() WHERE node_id = 'pause'")
        .await;
    api.drain().await;
    let hash = step(&api.run(&id).await, "ask")["contentHash"].clone();
    for change in [
        "UPDATE step SET question = 'Send 99999?' WHERE node_id = 'ask'",
        "UPDATE step SET output = output || '{\"extra\": 1}' WHERE node_id = 'ask'",
    ] {
        api.client.sql(change).await;
        assert_eq!(
            api.decide(&id, "ask", true, &hash).await.1["error"]["code"],
            "content_changed"
        );
        assert_eq!(step(&api.run(&id).await, "ask")["status"], "waiting");
    }
}

/// Kills the worker at its first, second, third... checkpoint and lets another one continue. Every such
/// run must end like the undisturbed run, and no finished step may run again.
#[sqlx::test]
async fn a_crash_at_any_point_changes_nothing(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = full_workflow(&api).await;
    let mut undisturbed: Option<BTreeMap<String, String>> = None;
    let mut interrupted = 0;
    let mut kills = 0;
    // The first round is undisturbed.
    for checkpoint in std::iter::once(i64::MAX).chain(0..) {
        let id = api.start(&workflow).await;
        let doomed = Worker::doomed(api.client.db.clone(), checkpoint);
        let mut killed = false;
        for round in 0..100 {
            assert!(round < 99, "the run did not end");
            let worked = if killed {
                api.worker().run_one().await.unwrap()
            } else {
                match doomed.run_one().await {
                    Ok(worked) => worked,
                    Err(Stop::Killed) => {
                        killed = true;
                        true
                    }
                    Err(Stop::Database(err)) => panic!("{err}"),
                }
            };
            if worked {
                continue;
            }
            let run = api.run(&id).await;
            if run["run"]["status"] != "waiting" {
                break;
            }
            let ask = step(&run, "ask");
            if ask["status"] == "waiting" {
                assert_eq!(
                    api.decide(&id, "ask", true, &ask["contentHash"]).await.0,
                    StatusCode::OK
                );
            } else {
                api.client
                    .sql("UPDATE step SET run_at = now() WHERE node_id = 'pause' AND status = 'waiting'")
                    .await;
            }
        }
        let run = api.run(&id).await;
        assert_eq!(
            run["run"]["status"], "succeeded",
            "killed at checkpoint {checkpoint}"
        );
        assert_eq!(step(&run, "sent")["output"], json!({ "text": "Sent 10000" }));
        assert_eq!(&statuses(&run), undisturbed.get_or_insert_with(|| statuses(&run)));
        let attempts = run["attempts"].as_array().unwrap();
        for node in statuses(&run)
            .iter()
            .filter(|(_, status)| *status == "succeeded")
            .map(|(node, _)| node)
        {
            let completed = attempts
                .iter()
                .filter(|a| a["nodeId"] == **node && a["outcome"] == "completed")
                .count();
            assert_eq!(completed, 1, "{node} at checkpoint {checkpoint}");
        }
        interrupted += attempts.iter().filter(|a| a["outcome"] == "interrupted").count();
        if checkpoint != i64::MAX {
            if !killed {
                break;
            }
            kills += 1;
        }
    }
    // Seven steps run, with four checkpoints each. Two more follow when the delay ends.
    assert_eq!(kills, 7 * 4 + 2);
    assert!(interrupted > 10, "{interrupted}");
}

#[sqlx::test]
async fn a_failing_step_stops_the_run(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(
            json!([
                ["start", "manual", { "input": {} }],
                ["long", "delay", { "seconds": 3600 }],
                ["bad", "set", { "fields": [{ "name": "x", "value": "{{ input.missing }}" }] }],
            ]),
            json!([["start", "main", "long"], ["start", "main", "bad"]]),
        )
        .await;
    let id = api.start(&workflow).await;
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "failed");
    assert_eq!(step(&run, "long")["status"], "cancelled");
    assert!(step(&run, "bad")["error"].as_str().unwrap().contains("Field “x”"));
}

#[sqlx::test]
async fn a_step_that_always_crashes_is_given_up(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(json!([["start", "manual", { "input": {} }]]), json!([]))
        .await;
    let id = api.start(&workflow).await;
    for _ in 0..5 {
        assert!(matches!(
            Worker::doomed(api.client.db.clone(), 0).run_one().await,
            Err(Stop::Killed)
        ));
    }
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "failed");
    assert!(step(&run, "start")["error"].as_str().unwrap().contains("5 times"));
}

#[sqlx::test]
async fn branches_overlap_in_time(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(
            json!([
                ["start", "manual", { "input": {} }], ["a", "delay", { "seconds": 1 }], ["b", "delay", { "seconds": 1 }],
                ["end", "join", {}],
            ]),
            json!([["start", "main", "a"], ["start", "main", "b"], ["a", "main", "end"], ["b", "main", "end"]]),
        )
        .await;
    let begin = Instant::now();
    let workers: Vec<_> = (0..2).map(|_| tokio::spawn(api.worker().run_forever())).collect();
    let id = api.start(&workflow).await;
    while api.run(&id).await["run"]["status"] != "succeeded" {
        assert!(begin.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    workers.iter().for_each(tokio::task::JoinHandle::abort);
    let run = api.run(&id).await;
    let time = |node: &str, field: &str| step(&run, node)[field].as_str().unwrap().to_owned();
    assert!(
        time("a", "startedAt") < time("b", "finishedAt") && time("b", "startedAt") < time("a", "finishedAt")
    );
}

/// Many workers on many runs: each step is completed once.
#[sqlx::test]
async fn workers_do_not_get_in_each_others_way(db: PgPool) {
    let api = Api::new(db).await;
    let mut nodes = vec![
        json!(["start", "manual", { "input": {} }]),
        json!(["end", "join", {}]),
    ];
    let mut edges = vec![];
    for i in 0..10 {
        nodes.push(json!([format!("n{i}"), "set", { "fields": [{ "name": "i", "value": i }] }]));
        edges.push(json!(["start", "main", format!("n{i}")]));
        edges.push(json!([format!("n{i}"), "main", "end"]));
    }
    let workflow = api.workflow(json!(nodes), json!(edges)).await;
    let mut runs = vec![];
    for _ in 0..10 {
        runs.push(api.start(&workflow).await);
    }
    futures::future::join_all((0..6).map(|_| api.drain())).await;
    api.drain().await;
    for id in runs {
        let run = api.run(&id).await;
        assert_eq!(run["run"]["status"], "succeeded");
        assert_eq!(run["attempts"].as_array().unwrap().len(), 12);
        assert_eq!(step(&run, "end")["output"].as_object().unwrap().len(), 10);
    }
}

#[sqlx::test]
async fn editing_does_not_change_a_run_in_progress(db: PgPool) {
    let api = Api::new(db).await;
    let set = |text: &str| json!(["say", "set", { "fields": [{ "name": "text", "value": text }] }]);
    let start = json!(["start", "manual", { "input": {} }]);
    let edges = json!([["start", "main", "say"]]);
    let workflow = api.workflow(json!([start, set("old")]), edges.clone()).await;
    let (first, second) = (api.start(&workflow).await, api.start(&workflow).await);
    let path = format!("/api/workflows/{workflow}");
    let body = |revision| json!({ "name": "Test", "revision": revision, "definition": definition(&json!([start, set("new")]), &edges) });
    api.ok("PUT", &path, body(2)).await;
    let third = api.start(&workflow).await;
    api.drain().await;
    for (id, version, text) in [(first, 1, "old"), (second, 1, "old"), (third, 2, "new")] {
        let run = api.run(&id).await;
        assert_eq!(
            (&run["run"]["version"], &step(&run, "say")["output"]["text"]),
            (&json!(version), &json!(text))
        );
    }
    let (status, answer) = api.call("PUT", &path, body(2)).await;
    assert_eq!(
        (status, &answer["error"]["code"]),
        (StatusCode::CONFLICT, &json!("changed_elsewhere"))
    );
    assert_eq!(
        api.ok("GET", &format!("/api/runs?workflow={workflow}"), Value::Null)
            .await
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        api.ok("GET", "/api/workflows", Value::Null).await[0]["lastRunStatus"],
        "succeeded"
    );
}

#[sqlx::test]
async fn an_incomplete_workflow_is_saved_but_does_not_run(db: PgPool) {
    let api = Api::new(db).await;
    let id = api.ok("POST", "/api/workflows", json!({ "name": "Draft" })).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/api/workflows/{id}");
    let nodes = json!([["start", "manual", { "input": {} }], ["wait", "delay", { "seconds": 0 }]]);
    let body = json!({ "name": "Draft", "revision": 1, "definition": definition(&nodes, &json!([])) });
    assert_eq!(
        api.ok("PUT", &path, body).await["problems"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (status, answer) = api.call("POST", &format!("{path}/runs"), Value::Null).await;
    assert_eq!(
        (status, &answer["error"]["code"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("has_problems"))
    );

    let unknown = json!([["start", "manual", { "input": {} }], ["x", "shell", { "command": "id" }]]);
    let body = json!({ "name": "Draft", "revision": 2, "definition": definition(&unknown, &json!([])) });
    assert_eq!(api.call("PUT", &path, body).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        api.call("POST", "/api/workflows", json!({ "name": " " })).await.0,
        StatusCode::BAD_REQUEST
    );
    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(api.call("GET", &path, Value::Null).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn deleting_a_workflow_ends_its_runs_quietly(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = full_workflow(&api).await;
    let id = api.start(&workflow).await;
    api.worker().run_one().await.unwrap();
    api.ok("DELETE", &format!("/api/workflows/{workflow}"), Value::Null)
        .await;
    api.drain().await;
    assert_eq!(
        api.call("GET", &format!("/api/runs/{id}"), Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test]
async fn workflows_and_runs_need_a_session(db: PgPool) {
    let api = Api::new(db).await;
    let id = uuid::Uuid::nil();
    for (method, path) in [
        ("GET", "/api/workflows".to_owned()),
        ("POST", "/api/workflows".to_owned()),
        ("GET", format!("/api/workflows/{id}")),
        ("PUT", format!("/api/workflows/{id}")),
        ("DELETE", format!("/api/workflows/{id}")),
        ("POST", format!("/api/workflows/{id}/runs")),
        ("GET", "/api/runs".to_owned()),
        ("GET", format!("/api/runs/{id}")),
        ("POST", format!("/api/runs/{id}/steps/x/decision")),
    ] {
        let answer = api.client.call(method, &path, "", json!({})).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}
