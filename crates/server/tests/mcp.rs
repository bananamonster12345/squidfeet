//! Tests of the MCP server: the protocol by hand, and whole tasks with the official client.

mod common;

use axum::http::{Request, StatusCode, header};
use common::{Answer, Api};
use rmcp::{
    ClientLifecycleMode, ClientServiceExt, RoleClient,
    model::{CallToolRequestParams, ProtocolVersion},
    service::RunningService,
    transport::{StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig},
};
use serde_json::{Value, json};
use sqlx::PgPool;

const MODERN: &str = "2026-07-28";

async fn key(api: &Api, level: &str) -> String {
    let body = json!({ "name": format!("Claude, {level}"), "level": level });
    let key = api.ok("POST", "/api/keys", body).await["key"].clone();
    key.as_str().unwrap().to_owned()
}

/// Sends one message with these headers.
async fn send(api: &Api, key: &str, headers: &[(&str, &str)], body: String) -> Answer {
    let mut request = Request::post("/mcp")
        .header(header::HOST, "localhost:8600")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    api.client.raw(request, body).await
}

fn message(method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string()
}

fn modern(mut params: Value) -> Value {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    params
}

/// Calls a tool in the older protocol, and returns whether it worked and its answer.
async fn tool(api: &Api, key: &str, name: &str, arguments: Value) -> (bool, Value) {
    let body = message("tools/call", json!({ "name": name, "arguments": arguments }));
    let answer = send(api, key, &[], body).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.json);
    let result = &answer.json["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    let value = serde_json::from_str(text).unwrap_or_else(|_| text.into());
    (result["isError"] == false, value)
}

#[sqlx::test]
async fn only_a_valid_key_opens_the_server(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "read").await;
    let ping = || message("ping", json!({}));
    let answer = send(&api, &key, &[], ping()).await;
    assert_eq!(
        (answer.status, &answer.json["result"]),
        (StatusCode::OK, &json!({}))
    );
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");

    let answer = send(&api, "sqf_wrong", &[], ping()).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    assert_eq!(answer.headers[header::WWW_AUTHENTICATE], "Bearer");
    // The login of the browser is not enough, or any page could try to use it.
    let request = Request::post("/mcp")
        .header(header::HOST, "localhost:8600")
        .header(header::COOKIE, &api.cookie);
    assert_eq!(
        api.client.raw(request, ping()).await.status,
        StatusCode::UNAUTHORIZED
    );
    // A page of another site, and a site that points its own name here.
    let answer = send(&api, &key, &[("origin", "https://evil.example")], ping()).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    let answer = send(&api, &key, &[("origin", common::ORIGIN)], ping()).await;
    assert_eq!(answer.status, StatusCode::OK);
    let request = Request::post("/mcp")
        .header(header::HOST, "evil.example")
        .header(header::AUTHORIZATION, format!("Bearer {key}"));
    assert_eq!(
        api.client.raw(request, ping()).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );
    // The key opens nothing else.
    let request = Request::get("/api/keys")
        .header(header::HOST, "localhost:8600")
        .header(header::AUTHORIZATION, format!("Bearer {key}"));
    assert_eq!(
        api.client.raw(request, String::new()).await.status,
        StatusCode::UNAUTHORIZED
    );

    // Only a hash is stored, and a deleted key stops working at once.
    let stored = api
        .client
        .text("SELECT string_agg(k::text || encode(key_hash, 'escape'), '') FROM access_key k")
        .await;
    assert!(!stored.contains(&key[4..]));
    let list = api.ok("GET", "/api/keys", Value::Null).await;
    assert!(list[0]["lastUsedAt"].is_string() && !list.to_string().contains(&key));
    let path = format!("/api/keys/{}", list[0]["id"].as_str().unwrap());
    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(
        send(&api, &key, &[], ping()).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test]
async fn the_protocol_rules_are_followed(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "read").await;
    let version = ("mcp-protocol-version", MODERN);
    let list = ("mcp-method", "tools/list");
    let check = async |headers: &[(&str, &str)], body: String, status: u16, code: i64| {
        let answer = send(&api, &key, headers, body.clone()).await;
        let found = (answer.status.as_u16(), answer.json["error"]["code"].as_i64());
        assert_eq!(found, (status, Some(code)), "{headers:?} {body} {}", answer.json);
        answer.json
    };

    // Revision 2026-07-28: each request names its version, and the headers must agree with the body.
    let body = message("tools/list", modern(json!({})));
    let answer = send(&api, &key, &[version, list], body.clone()).await;
    let result = &answer.json["result"];
    assert_eq!(result["resultType"], "complete");
    assert_eq!(
        result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "squidfeet"
    );
    assert_eq!(result["cacheScope"], "private");
    check(&[list], body.clone(), 400, -32020).await;
    check(&[version], body.clone(), 400, -32020).await;
    check(&[version, ("mcp-method", "ping")], body.clone(), 400, -32020).await;
    check(&[("mcp-protocol-version", "2025-11-25"), list], body, 400, -32020).await;
    check(&[version, list], message("tools/list", json!({})), 400, -32602).await;
    let future = message(
        "tools/list",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-01-01" } }),
    );
    let error = check(
        &[("mcp-protocol-version", "2099-01-01"), list],
        future,
        400,
        -32022,
    )
    .await;
    assert_eq!(error["error"]["data"]["requested"], "2099-01-01");
    assert_eq!(error["error"]["data"]["supported"][0], MODERN);
    let ping = message("ping", modern(json!({})));
    check(&[version, ("mcp-method", "ping")], ping, 404, -32601).await;

    let call = |name: &str| message("tools/call", modern(json!({ "name": name, "arguments": {} })));
    let method = ("mcp-method", "tools/call");
    check(
        &[version, method, ("mcp-name", "x")],
        call("list_runs"),
        400,
        -32020,
    )
    .await;
    check(&[version, method, ("mcp-name", "x")], call("x"), 400, -32602).await;
    let coded = ("mcp-name", "=?base64?bGlzdF9ydW5z?="); // list_runs
    let answer = send(&api, &key, &[version, method, coded], call("list_runs")).await;
    assert_eq!(answer.json["result"]["isError"], false);

    // Older revisions: errors of the protocol are normal answers.
    let hello = |v: &str| message("initialize", json!({ "protocolVersion": v }));
    for (asked, given) in [
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("1999", "2025-11-25"),
    ] {
        let answer = send(&api, &key, &[], hello(asked)).await;
        assert_eq!(answer.json["result"]["protocolVersion"], given);
        assert!(!answer.headers.contains_key("mcp-session-id"));
    }
    check(&[], message("resources/list", json!({})), 200, -32601).await;
    check(&[], "{".into(), 400, -32700).await;
    check(&[], "[]".into(), 400, -32600).await;
    let no_id = json!({ "jsonrpc": "2.0", "id": null, "method": "ping" });
    check(&[], no_id.to_string(), 400, -32600).await;
    let answer = api.client.call("GET", "/mcp", "", Value::Null).await;
    assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[sqlx::test]
async fn a_key_allows_only_its_level(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(json!([["start", "manual", { "input": {} }]]), json!([]))
        .await;
    let mut counts = Vec::new();
    for level in ["read", "run", "build"] {
        let key = key(&api, level).await;
        let answer = send(&api, &key, &[], message("tools/list", json!({}))).await;
        let tools = answer.json["result"]["tools"].as_array().unwrap().clone();
        counts.push(tools.len());
        for tool in &tools {
            assert_eq!(tool["inputSchema"]["type"], "object");
        }

        let arguments = json!({ "workflow": workflow, "waitSeconds": 0 });
        let (ok, _) = tool(&api, &key, "run_workflow", arguments).await;
        assert_eq!(ok, level != "read");
        let definition = json!({ "nodes": [], "edges": [] });
        let arguments = json!({ "workflow": workflow, "definition": definition, "revision": 2 });
        let (ok, answer) = tool(&api, &key, "update_workflow", arguments).await;
        assert_eq!(ok, level == "build", "{answer}");
    }
    assert_eq!(counts, [8, 11, 16]);
    // Nothing that needs a person, or that cannot be undone, has a tool.
    let key = key(&api, "build").await;
    let list = send(&api, &key, &[], message("tools/list", json!({}))).await;
    for tool in list.json["result"]["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        assert!(
            !["delete", "approve", "decide", "key"]
                .iter()
                .any(|w| name.contains(w)),
            "{name}"
        );
    }
}

#[sqlx::test]
async fn an_ai_app_finds_the_item_that_failed_and_runs_again(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "run").await;
    let workflow = api
        .workflow(
            json!([
                ["start", "manual", { "input": [{ "n": 1 }, {}] }],
                ["all", "loop", { "items": "{{ input }}" }],
                ["one", "set", { "fields": [{ "name": "v", "value": "{{ input.n }}" }] }],
            ]),
            json!([["start", "main", "all"], ["all", "each", "one"]]),
        )
        .await;
    let run = api.start(&workflow).await;
    api.drain().await;
    let (_, found) = tool(&api, &key, "get_run", json!({ "run": run })).await;
    assert_eq!(found["items"].as_array().unwrap().len(), 1, "{found}");
    let (_, item) = tool(&api, &key, "get_run", json!({ "run": found["items"][0]["run"] })).await;
    assert!(item["steps"][0]["error"].as_str().unwrap().contains("Field “v”"));

    let arguments = json!({ "run": run, "from": "all", "waitSeconds": 0 });
    let (ok, new) = tool(&api, &key, "replay_run", arguments).await;
    assert!(ok && new["run"]["replayOf"] == run.as_str(), "{new}");
}

#[sqlx::test]
async fn a_key_in_a_loop_is_slowed_down(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "read").await;
    let mut answers = Vec::new();
    for _ in 0..241 {
        answers.push(send(&api, &key, &[], message("ping", json!({}))).await.status);
    }
    assert!(answers[..240].iter().all(|s| *s == StatusCode::OK));
    assert_eq!(answers[240], StatusCode::TOO_MANY_REQUESTS);
}

type Client = RunningService<RoleClient, ()>;

/// The official client over a real connection.
async fn connect(address: &str, key: &str, lifecycle: ClientLifecycleMode) -> Client {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let config = StreamableHttpClientTransportConfig::with_uri(format!("{address}/mcp")).auth_header(key);
    ().serve_with_lifecycle(StreamableHttpClientTransport::from_config(config), lifecycle)
        .await
        .unwrap()
}

async fn use_tool(client: &Client, name: &'static str, arguments: Value) -> Value {
    let request = CallToolRequestParams::new(name).with_arguments(arguments.as_object().unwrap().clone());
    let result = client.call_tool(request).await.unwrap();
    let text = result.content[0].as_text().unwrap().text.clone();
    assert_ne!(result.is_error, Some(true), "{name}: {text}");
    serde_json::from_str(&text).unwrap_or_else(|_| text.into())
}

#[sqlx::test]
async fn the_official_client_builds_and_runs_a_workflow(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "build").await;
    let address = api.serve().await;
    let worker = api.worker();
    tokio::spawn(worker.clone().keep_forever());
    tokio::spawn(worker.run_forever());

    for lifecycle in [
        ClientLifecycleMode::Initialize,
        ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        },
    ] {
        let client = connect(&address, &key, lifecycle).await;
        assert_eq!(client.list_all_tools().await.unwrap().len(), 16);
        let guide = use_tool(&client, "workflow_guide", json!({})).await;
        assert!(guide.as_str().unwrap().contains("## Expressions"));

        // No positions, as an AI app would write it.
        let mut definition = json!({
            "nodes": [
                { "id": "start", "name": "Start", "type": "manual", "config": { "input": { "n": 1 } } },
                { "id": "double", "name": "Double", "type": "set",
                  "config": { "fields": [{ "name": "n", "value": "{{ input.typo * 2 }}" }] } },
                { "id": "ask", "name": "Ask", "type": "approval", "config": { "message": "Is {{ input.n }} right?" } },
            ],
            "edges": [{ "from": "start", "output": "main", "to": "double" }],
        });
        let checked = use_tool(&client, "check_workflow", json!({ "definition": definition })).await;
        assert_eq!(checked["problems"][0]["node"], "ask");
        let edges = definition["edges"].as_array_mut().unwrap();
        edges.push(json!({ "from": "double", "output": "main", "to": "ask" }));
        let created = use_tool(
            &client,
            "create_workflow",
            json!({ "name": "Made by AI", "definition": definition }),
        )
        .await;
        assert_eq!(created["problems"], json!([]));
        let id = &created["id"];

        let run = use_tool(&client, "run_workflow", json!({ "workflow": id })).await;
        assert_eq!(run["run"]["status"], "failed");
        let error = run["steps"][1]["error"].as_str().unwrap();
        assert!(error.contains("undefined"), "{error}");

        // It corrects its mistake, and gives other data to the run.
        definition["nodes"][1]["config"]["fields"][0]["value"] = "{{ input.n * 2 }}".into();
        let change = json!({ "workflow": id, "definition": definition, "revision": 1 });
        use_tool(&client, "update_workflow", change).await;
        let run = use_tool(
            &client,
            "run_workflow",
            json!({ "workflow": id, "input": { "n": 21 } }),
        )
        .await;
        assert_eq!(run["steps"][1]["output"], json!({ "n": 42 }));
        assert_eq!(run["steps"][2]["question"], "Is 42 right?");
        assert_eq!(run["run"]["status"], "waiting");
        assert_eq!(run["run"]["trigger"], "mcp");
        assert!(run["note"].as_str().unwrap().contains("only a person"));
        let run_id = run["run"]["id"].as_str().unwrap();
        assert_eq!(run["link"], format!("{address}/runs/{run_id}"));

        let step = use_tool(&client, "get_step", json!({ "run": run_id, "step": "double" })).await;
        assert_eq!(step["input"], json!({ "n": 21 }));
        use_tool(&client, "stop_run", json!({ "run": run_id })).await;
        let run = use_tool(&client, "get_run", json!({ "run": run_id })).await;
        assert_eq!(run["run"]["status"], "cancelled");
        let runs = use_tool(&client, "list_runs", json!({ "workflow": id })).await;
        assert_eq!(runs["runs"].as_array().unwrap().len(), 2);
        client.cancel().await.unwrap();
    }

    // The activity log names the key.
    let log = api.ok("GET", "/api/audit", Value::Null).await;
    let events = log["events"].as_array().unwrap();
    for action in [
        "workflow.created",
        "workflow.changed",
        "run.started",
        "run.stopped",
    ] {
        let event = events.iter().find(|e| e["action"] == action).unwrap();
        assert_eq!(event["detail"]["key"], "Claude, build", "{action}");
    }
}

#[sqlx::test]
async fn an_ai_app_can_turn_a_webhook_on_and_not_overwrite_a_person(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "build").await;
    let definition = json!({
        "nodes": [{ "id": "start", "name": "Start", "type": "webhook", "config": { "sample": {} } }], "edges": [],
    });
    let (_, created) = tool(
        &api,
        &key,
        "create_workflow",
        json!({ "name": "Hook", "definition": definition }),
    )
    .await;
    let id = &created["id"];
    let (ok, on) = tool(&api, &key, "turn_on_workflow", json!({ "workflow": id })).await;
    assert!(ok && on["active"]["version"] == 1);
    let address = on["webhookAddress"].as_str().unwrap();
    let path = address.strip_prefix(common::ORIGIN).unwrap();
    let hook = Request::post(path).header(header::HOST, "localhost:8600");
    assert_eq!(
        api.client.raw(hook, String::new()).await.status,
        StatusCode::ACCEPTED
    );
    let (_, again) = tool(&api, &key, "turn_on_workflow", json!({ "workflow": id })).await;
    assert!(again.get("webhookAddress").is_none());
    let (ok, _) = tool(&api, &key, "turn_off_workflow", json!({ "workflow": id })).await;
    assert!(ok);

    let path = format!("/api/workflows/{}", id.as_str().unwrap());
    let mine = api.ok("GET", &path, Value::Null).await;
    let body = json!({ "name": "Mine", "definition": mine["definition"], "revision": 1 });
    api.ok("PUT", &path, body).await;
    let change = json!({ "workflow": id, "definition": definition, "revision": 1 });
    let (ok, error) = tool(&api, &key, "update_workflow", change).await;
    assert!(!ok && error.as_str().unwrap().contains("changed"), "{error}");

    for (name, arguments) in [
        ("get_workflow", json!({ "workflow": "x" })),
        (
            "get_workflow",
            json!({ "workflow": "00000000-0000-0000-0000-000000000000" }),
        ),
        ("list_workflows", json!({ "extra": 1 })),
        ("get_run", json!([])),
        (
            "check_workflow",
            json!({ "definition": { "nodes": null, "edges": [] } }),
        ),
        (
            "run_workflow",
            json!({ "workflow": id, "input": "\u{0}", "waitSeconds": 0 }),
        ),
    ] {
        let (ok, error) = tool(&api, &key, name, arguments).await;
        assert!(!ok && error.is_string(), "{name}: {error}");
    }
}

#[sqlx::test]
async fn a_long_output_is_cut(db: PgPool) {
    let api = Api::new(db).await;
    let key = key(&api, "run").await;
    let long = "é".repeat(100_000);
    let workflow = api
        .workflow(json!([["start", "manual", { "input": long }]]), json!([]))
        .await;
    let run = api.start(&workflow).await;
    api.drain().await;
    let (_, short) = tool(&api, &key, "get_run", json!({ "run": run })).await;
    assert_eq!(short["steps"][0]["output"]["cut"], true);
    assert!(short.to_string().len() < 5_000);
    let (_, step) = tool(&api, &key, "get_step", json!({ "run": run, "step": "start" })).await;
    assert_eq!(step["output"]["bytes"], 200_002);
}
