//! Tests of schedules, webhooks and HTTP steps, against a real server on this computer.

mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use common::{Api, http, step, vault};
use serde_json::{Value, json};
use sqlx::PgPool;
use squidfeet::worker::{Stop, Worker};

type Received = (Method, String, HeaderMap, String);

/// Another service. It records what it receives.
#[derive(Clone, Default)]
struct Service {
    received: Arc<Mutex<Vec<Received>>>,
}

impl Service {
    async fn start() -> (Self, String) {
        let service = Self::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(answer).with_state(service.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (service, address)
    }

    fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }
}

async fn answer(
    State(service): State<Service>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let body = String::from_utf8(body.to_vec()).unwrap();
    let count = {
        let mut received = service.received.lock().unwrap();
        received.push((method, uri.to_string(), headers, body.clone()));
        received.len()
    };
    let json = |text: String| ([(header::CONTENT_TYPE, "application/json")], text).into_response();
    match uri.path() {
        "/ok" => (
            [("set-cookie", "a=secret"), ("content-type", "application/json")],
            r#"{"jobs":[1,2]}"#,
        )
            .into_response(),
        "/echo" => json(body),
        "/third-time" if count < 3 => (StatusCode::INTERNAL_SERVER_ERROR, "not yet").into_response(),
        "/third-time" => json("true".into()),
        "/busy" => (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "120")],
            "slow down",
        )
            .into_response(),
        "/slow" => {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            "late".into_response()
        }
        "/huge" => "x".repeat(1_500_000).into_response(),
        "/binary" => vec![0xff_u8, 0xfe].into_response(),
        "/null" => "a\0b".into_response(),
        "/same" => (StatusCode::FOUND, [("location", "/ok")]).into_response(),
        "/away" => (StatusCode::FOUND, [("location", "http://localhost:1/x?key=1")]).into_response(),
        _ => (StatusCode::NOT_FOUND, "no such page").into_response(),
    }
}

fn request(method: &str, url: &str, body: &str) -> Value {
    json!({ "method": method, "url": url, "headers": [], "body": body, "repeatable": false })
}

/// One HTTP step after a start step that holds `{"n": 7}`.
async fn call(api: &Api, config: Value, policy: Value) -> String {
    let nodes =
        json!([["start", "manual", { "input": { "n": 7, "key": "k1" } }], ["call", "http", config, policy]]);
    let workflow = api.workflow(nodes, json!([["start", "main", "call"]])).await;
    api.start(&workflow).await
}

#[sqlx::test]
async fn an_http_step_sends_and_receives_data(db: PgPool) {
    let api = Api::new(db).await;
    let (service, url) = Service::start().await;
    let config = json!({ "method": "POST", "url": format!("{url}/echo?n={{{{ input.n }}}}"), "repeatable": false,
        "headers": [{ "name": "X-Key", "value": "{{ input.key }}" }], "body": "{\"value\": {{ input.n }}}" });
    let run = call(&api, config, json!({})).await;
    api.drain().await;
    let result = api.run(&run).await;
    assert_eq!(step(&result, "call")["output"]["body"], json!({ "value": 7 }));
    let (method, path, headers, _) = service.received.lock().unwrap()[0].clone();
    assert_eq!((method, path.as_str()), (Method::POST, "/echo?n=7"));
    assert_eq!(headers["x-key"], "k1");
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(headers["idempotency-key"], format!("{run}-call"));

    let run = call(&api, request("GET", &format!("{url}/same"), ""), json!({})).await;
    api.drain().await;
    let result = api.run(&run).await;
    assert_eq!(step(&result, "call")["output"]["body"], json!({ "jobs": [1, 2] }));
    assert_eq!(
        step(&result, "call")["output"]["headers"]["set-cookie"],
        Value::Null
    );
}

#[sqlx::test]
async fn failures_are_explained(db: PgPool) {
    let api = Api::new(db).await;
    let (_, url) = Service::start().await;
    for (address, expected) in [
        (format!("{url}/missing"), "404 Not Found: no such page"),
        (format!("{url}/huge"), "larger than 1 MB"),
        (format!("{url}/binary"), "not text"),
        (format!("{url}/null"), "null character"),
        (format!("{url}/away"), "points to http://localhost:1/x. Enter"),
        (format!("{url}/slow"), "No complete answer within 1 seconds"),
        ("http://127.0.0.1:1/".into(), "Cannot connect"),
        ("http://localhost:1/".into(), "private network"),
        ("{{ input.key }}".into(), "address is not valid"),
        ("{{ input.nothing }}".into(), "address failed"),
    ] {
        let run = call(&api, request("GET", &address, ""), json!({ "timeoutSeconds": 1 })).await;
        api.drain().await;
        let result = api.run(&run).await;
        assert_eq!(result["run"]["status"], "failed", "{address}");
        let error = step(&result, "call")["error"].as_str().unwrap();
        assert!(error.contains(expected), "{address}: {error}");
        assert!(!error.contains("key=1"));
    }
}

#[sqlx::test]
async fn a_failed_request_is_repeated_with_growing_pauses(db: PgPool) {
    let api = Api::new(db).await;
    let (service, url) = Service::start().await;
    let policy = json!({ "attempts": 3, "waitSeconds": 60 });
    let run = call(
        &api,
        request("GET", &format!("{url}/third-time"), ""),
        policy.clone(),
    )
    .await;
    let pause = "SELECT round(extract(epoch FROM run_at - now()))::text FROM step WHERE node_id = 'call'";
    for expected in ["60", "120"] {
        api.drain().await;
        assert_eq!(step(&api.run(&run).await, "call")["status"], "queued");
        assert_eq!(api.client.text(pause).await, expected);
        api.client
            .sql("UPDATE step SET run_at = now() WHERE status = 'queued'")
            .await;
    }
    api.drain().await;
    let result = api.run(&run).await;
    assert_eq!(
        (&result["run"]["status"], service.count()),
        (&json!("succeeded"), 3)
    );
    assert_eq!(step(&result, "call")["error"], Value::Null);
    let attempts = result["attempts"].as_array().unwrap();
    assert!(
        attempts[1]["error"].as_str().unwrap().contains("500"),
        "{attempts:?}"
    );

    // The service's own wish counts, if it is longer.
    let run = call(&api, request("POST", &format!("{url}/busy"), ""), policy).await;
    api.drain().await;
    assert_eq!(step(&api.run(&run).await, "call")["status"], "queued");
    assert_eq!(
        api.client
            .text("SELECT max(round(extract(epoch FROM run_at - now())))::text FROM step WHERE status = 'queued'")
            .await,
        "120"
    );
}

#[sqlx::test]
async fn the_error_path_is_taken(db: PgPool) {
    let api = Api::new(db).await;
    let (_, url) = Service::start().await;
    let nodes = json!([
        ["start", "manual", { "input": { "n": 7 } }],
        ["call", "http", request("GET", &format!("{url}/missing"), ""), { "onError": "continue" }],
        ["fine", "set", { "fields": [] }],
        ["handle", "set", { "fields": [{ "name": "text", "value": "{{ input.response.status }} for {{ input.input.n }}" }] }],
    ]);
    let edges = json!([
        ["start", "main", "call"],
        ["call", "main", "fine"],
        ["call", "error", "handle"]
    ]);
    let workflow = api.workflow(nodes, edges).await;
    let run = api.start(&workflow).await;
    api.drain().await;
    let result = api.run(&run).await;
    assert_eq!(result["run"]["status"], "succeeded");
    assert_eq!(step(&result, "handle")["output"]["text"], "404 for 7");
    assert_eq!(step(&result, "fine")["status"], "skipped");
    assert!(step(&result, "call")["error"].as_str().unwrap().contains("404"));
}

/// Kills the worker at each point around a request. A request that must not be repeated is never sent
/// twice, and one that can be repeated always ends well.
#[sqlx::test]
async fn a_crash_never_sends_a_request_twice(db: PgPool) {
    let api = Api::new(db).await;
    let (service, url) = Service::start().await;
    for repeatable in [false, true] {
        let (mut uncertain, mut kills) = (0, 0);
        for checkpoint in 0.. {
            let before = service.count();
            let mut config = request("POST", &format!("{url}/echo"), "{\"a\": 1}");
            config["repeatable"] = json!(repeatable);
            let run = call(&api, config, json!({})).await;
            let doomed = Worker::doomed(api.client.db.clone(), http(), vault(), checkpoint);
            let killed = loop {
                match doomed.run_one().await {
                    Ok(true) => {}
                    Ok(false) => break false,
                    Err(Stop::Killed) => break true,
                    Err(Stop::Database(err)) => panic!("{err}"),
                }
            };
            api.wait_for_rollback().await;
            api.drain().await;
            let sent = service.count() - before;
            let result = api.run(&run).await;
            if step(&result, "call")["status"] == "uncertain" {
                assert!(!repeatable && sent <= 1, "checkpoint {checkpoint}, sent {sent}");
                assert_eq!(result["run"]["status"], "waiting");
                uncertain += 1;
                let path = format!("/api/runs/{run}/steps/call/uncertain");
                api.ok("POST", &path, json!({ "sendAgain": sent == 0 })).await;
                assert_eq!(
                    api.call("POST", &path, json!({ "sendAgain": true })).await.0,
                    StatusCode::CONFLICT
                );
                api.drain().await;
                assert_eq!(service.count() - before, 1);
            }
            assert!(
                repeatable || service.count() - before == 1,
                "checkpoint {checkpoint}"
            );
            assert_eq!(
                api.run(&run).await["run"]["status"],
                "succeeded",
                "checkpoint {checkpoint}"
            );
            if !killed {
                break;
            }
            kills += 1;
        }
        // Four points of the start step and six of the request. Three of these come after the request was
        // announced and before its answer was saved, so its fate is unknown.
        assert_eq!((kills, uncertain), (10, if repeatable { 0 } else { 3 }));
    }
}

#[sqlx::test]
async fn a_lost_answer_is_not_a_reason_to_send_again(db: PgPool) {
    let api = Api::new(db).await;
    let (service, url) = Service::start().await;
    let policy = json!({ "attempts": 5, "waitSeconds": 1, "timeoutSeconds": 1, "onError": "continue" });
    let run = call(&api, request("POST", &format!("{url}/slow"), ""), policy).await;
    api.drain().await;
    assert_eq!(
        (
            step(&api.run(&run).await, "call")["status"].as_str(),
            service.count()
        ),
        (Some("uncertain"), 1)
    );
}

#[sqlx::test]
async fn a_run_can_be_stopped(db: PgPool) {
    let api = Api::new(db).await;
    let (service, url) = Service::start().await;
    let run = call(&api, request("POST", &format!("{url}/slow"), ""), json!({})).await;
    let worker = api.worker();
    let work = tokio::spawn(async move { while worker.run_one().await.unwrap() {} });
    while service.count() == 0 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let path = format!("/api/runs/{run}/stop");
    api.ok("POST", &path, Value::Null).await;
    work.await.unwrap();
    let result = api.run(&run).await;
    assert_eq!(result["run"]["status"], "cancelled");
    assert_eq!(
        (&step(&result, "call")["status"], &step(&result, "call")["output"]),
        (&json!("cancelled"), &Value::Null)
    );
    assert_eq!(result["attempts"][1]["outcome"], "cancelled");
    assert_eq!(api.call("POST", &path, Value::Null).await.0, StatusCode::CONFLICT);
}

async fn scheduled(api: &Api) -> String {
    let nodes = json!([["tick", "schedule", { "cron": "*/5 * * * *", "timezone": "Asia/Singapore" }]]);
    api.workflow(nodes, json!([])).await
}

#[sqlx::test]
async fn a_schedule_starts_runs_until_it_is_turned_off(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = scheduled(&api).await;
    let path = format!("/api/workflows/{workflow}");
    let runs = async || {
        api.ok("GET", &format!("/api/runs?workflow={workflow}"), Value::Null)
            .await
    };
    api.client.sql("UPDATE workflow SET next_run_at = now()").await;
    api.drain().await;
    assert_eq!(runs().await, json!([]), "a workflow that is off must not start");

    api.ok("POST", &format!("{path}/active"), Value::Null).await;
    assert!(api.ok("GET", &path, Value::Null).await["active"]["nextRunAt"].is_string());
    api.drain().await;
    assert_eq!(runs().await, json!([]), "it is not due yet");
    // The server was off for a day. One run makes up for it.
    api.client
        .sql("UPDATE workflow SET next_run_at = '2026-01-01T00:00:00Z'")
        .await;
    api.drain().await;
    let list = runs().await;
    assert_eq!(
        (list.as_array().unwrap().len(), &list[0]["trigger"]),
        (1, &json!("schedule"))
    );
    let run = api.run(list[0]["id"].as_str().unwrap()).await;
    assert_eq!(
        step(&run, "tick")["output"],
        json!({ "scheduledAt": "2026-01-01T00:00:00Z" })
    );
    let future =
        "SELECT (next_run_at > now() AND next_run_at <= now() + interval '5 min')::text FROM workflow";
    assert_eq!(api.client.text(future).await, "true");

    api.ok("DELETE", &format!("{path}/active"), Value::Null).await;
    assert_eq!(api.ok("GET", &path, Value::Null).await["active"], Value::Null);
    // It still runs by hand.
    api.start(&workflow).await;
    api.drain().await;
    assert_eq!(runs().await[0]["trigger"], "manual");
}

#[sqlx::test]
async fn a_crash_neither_loses_nor_repeats_a_scheduled_run(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = scheduled(&api).await;
    api.ok("POST", &format!("/api/workflows/{workflow}/active"), Value::Null)
        .await;
    for checkpoint in 0..2 {
        api.client.sql("UPDATE workflow SET next_run_at = now()").await;
        let doomed = Worker::doomed(api.client.db.clone(), http(), vault(), checkpoint);
        assert!(matches!(doomed.run_one().await, Err(Stop::Killed)));
        api.wait_for_rollback().await;
        api.drain().await;
        let count = api
            .client
            .text("SELECT count(*)::text FROM execution WHERE status = 'succeeded'")
            .await;
        assert_eq!(count, (checkpoint + 1).to_string());
    }
}

#[sqlx::test]
async fn a_webhook_starts_the_active_version(db: PgPool) {
    let api = Api::new(db).await;
    let set = |value: &str| json!(["say", "set", { "fields": [{ "name": "text", "value": value }] }]);
    let hook = json!(["hook", "webhook", { "sample": { "body": { "name": "sample" } } }]);
    let edges = json!([["hook", "main", "say"]]);
    let workflow = api
        .workflow(json!([hook, set("Hi {{ trigger.body.name }}")]), edges.clone())
        .await;
    let path = format!("/api/workflows/{workflow}");
    let url = api.ok("POST", &format!("{path}/active"), Value::Null).await["hookUrl"]
        .as_str()
        .unwrap()
        .to_owned();
    let address = url.strip_prefix("http://localhost:8600").unwrap().to_owned();
    // Later edits have no effect until the workflow is turned on again.
    let changed = common::definition(&json!([hook, set("changed")]), &edges);
    api.ok(
        "PUT",
        &path,
        json!({ "name": "Test", "revision": 2, "definition": changed }),
    )
    .await;
    assert_eq!(
        api.ok("GET", &path, Value::Null).await["active"]["isCurrent"],
        false
    );

    let post = async |address: &str, kind: &str, body: String| {
        let request = Request::post(address)
            .header(header::HOST, "localhost:8600")
            .header(header::CONTENT_TYPE, kind)
            .header(header::AUTHORIZATION, "Bearer secret")
            .header("x-event", "push");
        let answer = api.client.raw(request, body).await;
        (answer.status, answer.json)
    };
    let (status, answer) = post(
        &format!("{address}?a=1"),
        "application/json",
        r#"{"name":"Ann"}"#.into(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    api.drain().await;
    let run = api.run(answer["run"].as_str().unwrap()).await;
    assert_eq!(step(&run, "say")["output"]["text"], "Hi Ann");
    let data = &step(&run, "hook")["output"];
    assert_eq!(
        (&data["query"]["a"], &data["headers"]["x-event"]),
        (&json!("1"), &json!("push"))
    );
    assert_eq!(data["headers"]["authorization"], Value::Null);

    let (_, answer) = post(&address, "application/x-www-form-urlencoded", "name=Bo+B".into()).await;
    api.drain().await;
    assert_eq!(
        step(&api.run(answer["run"].as_str().unwrap()).await, "say")["output"]["text"],
        "Hi Bo B"
    );
    assert_eq!(
        post(&address, "application/json", "{".into()).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(&address, "text/plain", "x".repeat(1_100_000)).await.0,
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // By hand, the sample stands in for a request.
    let run = api.start(&workflow).await;
    api.drain().await;
    assert_eq!(
        step(&api.run(&run).await, "hook")["output"]["body"]["name"],
        "sample"
    );

    // A flood stops at a limit.
    api.client.sql("INSERT INTO execution (workflow_id, version_id) SELECT id, active_version_id FROM workflow, generate_series(1, 100)").await;
    assert_eq!(
        post(&address, "text/plain", String::new()).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    api.client
        .sql("UPDATE execution SET status = 'failed', finished_at = now()")
        .await;

    let new = api.ok("POST", &format!("{path}/hook"), Value::Null).await["hookUrl"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        post(&address, "text/plain", String::new()).await.0,
        StatusCode::NOT_FOUND
    );
    let address = new.strip_prefix("http://localhost:8600").unwrap();
    assert_eq!(
        post(address, "text/plain", String::new()).await.0,
        StatusCode::ACCEPTED
    );
    api.ok("DELETE", &format!("{path}/active"), Value::Null).await;
    assert_eq!(
        post(address, "text/plain", String::new()).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.client
            .text("SELECT count(*)::text FROM workflow WHERE hook_hash IS NOT NULL")
            .await,
        "1"
    );
}

#[sqlx::test]
async fn only_workflows_with_a_trigger_can_be_turned_on(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(json!([["start", "manual", { "input": {} }]]), json!([]))
        .await;
    let (status, answer) = api
        .call("POST", &format!("/api/workflows/{workflow}/active"), Value::Null)
        .await;
    assert_eq!(
        (status, &answer["error"]["code"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("starts_by_hand"))
    );
}

#[sqlx::test]
async fn old_runs_are_deleted(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = scheduled(&api).await;
    for _ in 0..3 {
        api.start(&workflow).await;
    }
    api.drain().await;
    api.start(&workflow).await;
    api.client
        .sql("UPDATE execution SET finished_at = now() - interval '91 days' WHERE id IN (SELECT id FROM execution WHERE status = 'succeeded' LIMIT 2)")
        .await;
    squidfeet::worker::delete_old_runs(&api.client.db, 90)
        .await
        .unwrap();
    assert_eq!(api.client.text("SELECT count(*)::text FROM execution").await, "2");
}
