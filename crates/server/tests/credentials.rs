//! Credentials: a planted secret must reach the right service, and nothing else.

mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::IntoResponse,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use common::{Api, step};
use serde_json::{Value, json};
use sqlx::PgPool;
use squidfeet::{vault::Vault, worker::Worker};

const CANARY: &str = "canary/s3cret+\"value";

#[derive(Clone, Default)]
struct Echo(Arc<Mutex<Vec<(String, HeaderMap)>>>);

/// A service that repeats everything that it receives, also in other encodings.
async fn echo(State(seen): State<Echo>, uri: Uri, headers: HeaderMap, body: Bytes) -> impl IntoResponse {
    seen.0.lock().unwrap().push((uri.to_string(), headers.clone()));
    let all: Vec<String> = headers
        .iter()
        .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap()))
        .collect();
    let answer = json!({
        "uri": uri.to_string(), "headers": all, "body": String::from_utf8_lossy(&body),
        "plain": CANARY, "coded": BASE64_STANDARD.encode(CANARY), CANARY: 1,
    });
    let status = match uri.path() {
        "/fail" => StatusCode::BAD_REQUEST,
        "/move" => StatusCode::FOUND,
        _ => StatusCode::OK,
    };
    let location = format!("/other?token={CANARY}").replace('"', "%22");
    (
        status,
        [
            ("content-type", "application/json"),
            ("location", &location),
            ("x-echo", CANARY),
        ],
        answer.to_string(),
    )
        .into_response()
}

async fn service() -> (Echo, String) {
    let seen = Echo::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let app = Router::new().fallback(echo).with_state(seen.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (seen, host)
}

async fn credential(api: &Api, kind: &str, field: &str, host: &str) -> String {
    let body = json!({ "name": format!("Test {kind}"), "kind": kind, "field": field, "hosts": host, "secret": CANARY });
    api.ok("POST", "/api/credentials", body).await["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn workflow(api: &Api, url: &str, credential: &str, policy: Value) -> String {
    let config = json!({ "method": "GET", "url": url, "credential": credential });
    api.workflow(
        json!([["start", "manual", { "input": {} }], ["call", "http", config, policy]]),
        json!([["start", "main", "call"]]),
    )
    .await
}

async fn allow(api: &Api, credential: &str, workflow: &str) {
    let path = format!("/api/credentials/{credential}/workflows/{workflow}");
    api.ok("PUT", &path, Value::Null).await;
}

/// All text in the database, as somebody with a stolen backup would search it.
async fn everything(api: &Api) -> String {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables WHERE table_schema = 'public'",
    )
    .fetch_all(&api.client.db)
    .await
    .unwrap();
    let mut all = String::new();
    for table in tables {
        let sql = format!("SELECT coalesce(string_agg(t::text, ' '), '') FROM \"{table}\" t");
        all += &sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql))
            .fetch_one(&api.client.db)
            .await
            .unwrap();
    }
    all
}

#[sqlx::test]
async fn a_planted_secret_reaches_only_the_service(db: PgPool) {
    let api = Api::new(db).await;
    let (seen, host) = service().await;
    let once = json!({ "attempts": 1 });
    for (kind, field) in [
        ("bearer", ""),
        ("header", "X-Key"),
        ("query", "key"),
        ("basic", "me"),
    ] {
        let id = credential(&api, kind, field, &host).await;
        for path in ["ok", "fail", "move"] {
            let workflow = workflow(
                &api,
                &format!("http://{host}/{path}?a=1&key=mine"),
                &id,
                once.clone(),
            )
            .await;
            allow(&api, &id, &workflow).await;
            let run = api.start(&workflow).await;
            api.drain().await;
            let run = api.run(&run).await;
            let status = if path == "ok" { "succeeded" } else { "failed" };
            assert_eq!(run["run"]["status"], status, "{run}");
            // The run says which credential was used, and shows the request without the secret.
            let request = &run["attempts"][1]["request"];
            assert_eq!(request["credential"], format!("Test {kind}"));
            assert_eq!(request["url"], format!("http://{host}/{path}?a=1&key=mine"));
            assert!(!run.to_string().contains("s3cret"), "{run}");
        }
        let (uri, headers) = seen.0.lock().unwrap().last().unwrap().clone();
        let header = |name: &str| {
            headers
                .get(name)
                .map(|v| v.to_str().unwrap().to_owned())
                .unwrap_or_default()
        };
        match kind {
            "bearer" => assert_eq!(header("authorization"), format!("Bearer {CANARY}")),
            "header" => assert_eq!(header("x-key"), CANARY),
            "basic" => {
                let pair = BASE64_STANDARD.encode(format!("me:{CANARY}"));
                assert_eq!(header("authorization"), format!("Basic {pair}"));
            }
            _ => assert!(uri.ends_with("?a=1&key=canary%2Fs3cret%2B%22value"), "{uri}"),
        }
    }
    // A redirect is not followed, or the secret could go somewhere else.
    assert_eq!(seen.0.lock().unwrap().len(), 12);

    let stored = everything(&api).await;
    let hex: String = CANARY.bytes().map(|b| format!("{b:02x}")).collect();
    for form in ["s3cret", &BASE64_STANDARD.encode(CANARY)[..20], &hex] {
        assert!(!stored.contains(form), "{form}");
    }
    let list = api.ok("GET", "/api/credentials", Value::Null).await;
    assert!(!list.to_string().contains("s3cret") && list[0]["lastUsedAt"].is_string());
}

#[sqlx::test]
async fn a_credential_needs_permission_and_the_right_host(db: PgPool) {
    let api = Api::new(db).await;
    let (seen, host) = service().await;
    let id = credential(&api, "bearer", "", &host).await;
    let once = json!({ "attempts": 1 });
    let workflow_id = workflow(&api, &format!("http://{host}/ok"), &id, once.clone()).await;
    let start = format!("/api/workflows/{workflow_id}/runs");
    let (status, error) = api.call("POST", &start, Value::Null).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "credential_not_allowed");

    // Taken away while a run is open.
    allow(&api, &id, &workflow_id).await;
    let run = api.start(&workflow_id).await;
    let path = format!("/api/credentials/{id}/workflows/{workflow_id}");
    api.ok("DELETE", &path, Value::Null).await;
    api.drain().await;
    let run = api.run(&run).await;
    let error = step(&run, "call")["error"].as_str().unwrap();
    assert!(error.contains("not allowed"), "{error}");

    let (other_seen, other) = service().await;
    for (url, reason) in [
        (format!("http://{other}/ok"), "is only for"),
        ("https://example.com/".into(), "is only for"),
        (format!("http://{}@{host}/", "user"), "user name"),
    ] {
        let elsewhere = workflow(&api, &url, &id, once.clone()).await;
        allow(&api, &id, &elsewhere).await;
        let run = api.start(&elsewhere).await;
        api.drain().await;
        let run = api.run(&run).await;
        let error = step(&run, "call")["error"].as_str().unwrap();
        assert!(error.contains(reason), "{url}: {error}");
    }
    // Without encryption, a secret goes only to private hosts that were named.
    let plain = credential(&api, "bearer", "", "example.com").await;
    let open = workflow(&api, "http://example.com/", &plain, once).await;
    allow(&api, &plain, &open).await;
    let run = api.start(&open).await;
    api.drain().await;
    let run = api.run(&run).await;
    let error = step(&run, "call")["error"].as_str().unwrap();
    assert!(error.contains("https"), "{error}");
    assert!(seen.0.lock().unwrap().is_empty() && other_seen.0.lock().unwrap().is_empty());
}

#[sqlx::test]
async fn a_changed_or_swapped_record_is_not_used(db: PgPool) {
    let api = Api::new(db).await;
    let (seen, host) = service().await;
    let (evil_seen, evil) = service().await;
    let id = credential(&api, "bearer", "", &host).await;
    let other = credential(&api, "header", "X-Key", &host).await;
    let mut workflows = Vec::new();
    for (target, credential) in [(&host, &id), (&evil, &id)] {
        let workflow = workflow(
            &api,
            &format!("http://{target}/ok"),
            credential,
            json!({ "attempts": 1 }),
        )
        .await;
        allow(&api, credential, &workflow).await;
        workflows.push(workflow);
    }
    let run_error = async |workflow: &str| {
        let run = api.start(workflow).await;
        api.drain().await;
        let run = api.run(&run).await;
        step(&run, "call")["error"].as_str().unwrap_or("").to_owned()
    };
    assert_eq!(run_error(&workflows[0]).await, "");

    // Somebody with access to the database points the secret at their own server.
    sqlx::query("UPDATE credential SET hosts = ARRAY[$1] WHERE id = $2::uuid")
        .bind(&evil)
        .bind(&id)
        .execute(&api.client.db)
        .await
        .unwrap();
    assert!(run_error(&workflows[1]).await.contains("changed outside"));
    // Or puts the secret of one credential into another.
    sqlx::query(
        "UPDATE credential SET hosts = ARRAY[$1], secret = o.secret, wrapped_key = o.wrapped_key
         FROM credential o WHERE credential.id = $2::uuid AND o.id = $3::uuid",
    )
    .bind(&host)
    .bind(&id)
    .bind(&other)
    .execute(&api.client.db)
    .await
    .unwrap();
    assert!(run_error(&workflows[0]).await.contains("changed outside"));
    assert_eq!(seen.0.lock().unwrap().len(), 1);
    assert!(evil_seen.0.lock().unwrap().is_empty());

    // Entering the secret again repairs it, and keeps the permission.
    let body = json!({ "name": "Again", "kind": "bearer", "field": "", "hosts": host, "secret": CANARY });
    api.ok("PUT", &format!("/api/credentials/{id}"), body).await;
    assert_eq!(run_error(&workflows[0]).await, "");

    let run = api.start(&workflows[0]).await;
    let stranger = Vault::from_hex(&"aa".repeat(32)).unwrap();
    let worker = Worker::new(api.client.db.clone(), Arc::default(), common::http(), stranger);
    while worker.run_one().await.unwrap() {}
    let run = api.run(&run).await;
    let error = step(&run, "call")["error"].as_str().unwrap();
    assert!(error.contains("another master key"), "{error}");
}

#[sqlx::test]
async fn wrong_input_is_explained_and_an_ai_app_cannot_give_permission(db: PgPool) {
    let api = Api::new(db).await;
    let good = json!({ "name": "A", "kind": "header", "field": "X-Key", "hosts": "https://a.example/x, B.example", "secret": "123456" });
    for (part, value) in [
        ("name", ""),
        ("field", "a b"),
        ("field", "Host"),
        ("hosts", ""),
        ("hosts", "*.example.com"),
        ("secret", "12345"),
        ("secret", "123\n456"),
    ] {
        let mut body = good.clone();
        body[part] = value.into();
        let (status, error) = api.call("POST", "/api/credentials", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error["error"]["fields"][part].is_string(), "{part}: {error}");
        assert!(!error.to_string().contains("456"));
    }
    let id = api.ok("POST", "/api/credentials", good).await["id"].clone();
    let list = api.ok("GET", "/api/credentials", Value::Null).await;
    assert_eq!(list[0]["hosts"], json!(["a.example", "b.example"]));

    let id = id.as_str().unwrap();
    let workflow = workflow(&api, "https://a.example/", id, json!({ "attempts": 1 })).await;
    let key = api
        .ok("POST", "/api/keys", json!({ "name": "AI", "level": "build" }))
        .await["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/api/credentials/{id}/workflows/{workflow}");
    let request = axum::http::Request::put(&path)
        .header("host", "localhost:8600")
        .header("origin", common::ORIGIN)
        .header("authorization", format!("Bearer {key}"));
    assert_eq!(
        api.client.raw(request, String::new()).await.status,
        StatusCode::UNAUTHORIZED
    );
    api.ok("DELETE", &format!("/api/credentials/{id}"), Value::Null)
        .await;
    let (status, _) = api
        .call("POST", &format!("/api/workflows/{workflow}/runs"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
