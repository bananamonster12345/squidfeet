//! Workflows that use the tools of other MCP servers. The servers here run the official library.

mod common;

use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, request::Parts},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
};
use common::{Api, step};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
        PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde_json::{Value, json};
use sqlx::PgPool;

const HANDSHAKE: &[ProtocolVersion] = &[ProtocolVersion::V_2025_06_18, ProtocolVersion::V_2025_11_25];
const SECRET: &str = "a-planted-secret/1";

#[derive(Clone)]
struct Office {
    versions: Cow<'static, [ProtocolVersion]>,
}

fn tools() -> Vec<Tool> {
    let tools = json!([
        { "name": "add", "description": "Adds two numbers.", "inputSchema": { "type": "object",
          "properties": { "a": { "type": "integer", "x-mcp-header": "First" }, "b": { "type": "integer" } },
          "required": ["a", "b"] } },
        { "name": "fail", "inputSchema": { "type": "object" } },
        { "name": "who", "inputSchema": { "type": "object" } },
    ]);
    serde_json::from_value(tools).unwrap()
}

impl ServerHandler for Office {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        self.versions.clone()
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    // The library compares the marked arguments with their headers.
    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools().into_iter().find(|t| t.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = Value::from(request.arguments.unwrap_or_default());
        let text = |t: String| vec![ContentBlock::text(t)];
        let result = match request.name.as_ref() {
            "add" => {
                let sum = args["a"].as_i64().unwrap() + args["b"].as_i64().unwrap();
                CallToolResult::structured(json!({ "sum": sum }))
            }
            "fail" => CallToolResult::error(text("The office is closed.".into())),
            _ => {
                let parts = context.extensions.get::<Parts>().unwrap();
                let login = parts.headers["authorization"].to_str().unwrap();
                CallToolResult::success(text(format!("You sent {login}")))
            }
        };
        Ok(result.into())
    }
}

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<HeaderMap>>>);

async fn watch(State(seen): State<Seen>, request: axum::extract::Request, next: Next) -> Response {
    let mut headers = request.headers().clone();
    headers.insert("x-verb", request.method().as_str().parse().unwrap());
    seen.0.lock().unwrap().push(headers);
    next.run(request).await
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}/mcp")
}

async fn office(versions: &'static [ProtocolVersion], sessions: bool, plain: bool) -> (Seen, String) {
    let seen = Seen::default();
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(sessions)
        .with_json_response(plain);
    let handler = Office {
        versions: Cow::Borrowed(versions),
    };
    let service: StreamableHttpService<Office, LocalSessionManager> =
        StreamableHttpService::new(move || Ok(handler.clone()), Default::default(), config);
    let router = Router::new()
        .route_service("/mcp", service)
        .layer(from_fn_with_state(seen.clone(), watch));
    (seen, serve(router).await)
}

async fn workflow(api: &Api, config: Value, policy: Value) -> String {
    api.workflow(
        json!([["start", "manual", { "input": { "n": 40 } }], ["call", "mcp", config, policy]]),
        json!([["start", "main", "call"]]),
    )
    .await
}

async fn run(api: &Api, workflow: &str) -> Value {
    let run = api.start(workflow).await;
    api.drain().await;
    api.run(&run).await
}

#[sqlx::test]
async fn a_workflow_calls_tools_in_every_protocol_style(db: PgPool) {
    let api = Api::new(db).await;
    let all = ProtocolVersion::KNOWN_VERSIONS;
    for (versions, sessions, plain) in [
        (all, true, false),
        (all, false, true),
        (HANDSHAKE, true, false),
        (HANDSHAKE, false, true),
    ] {
        let style = format!("{} versions, sessions: {sessions}, JSON: {plain}", versions.len());
        let (seen, url) = office(versions, sessions, plain).await;
        let add =
            json!({ "url": url, "tool": "add", "arguments": { "a": "{{ input.n }}", "b": "{{ 1 + 1 }}" } });
        let id = workflow(&api, add, json!({ "attempts": 1 })).await;
        let done = run(&api, &id).await;
        assert_eq!(
            step(&done, "call")["output"]["data"],
            json!({ "sum": 42 }),
            "{style}: {done}"
        );
        assert_eq!(done["attempts"][1]["request"]["tool"], "add");

        let seen = std::mem::take(&mut *seen.0.lock().unwrap());
        if versions.len() == all.len() {
            // A list and a call, and the marked argument also in a header.
            assert_eq!(seen.len(), 2, "{style}");
            assert_eq!(seen[1]["mcp-param-first"], "40");
        } else {
            let last = seen.last().unwrap();
            assert_eq!(last["mcp-protocol-version"], "2025-11-25");
            // A session that was opened is closed again.
            assert_eq!(last.contains_key("mcp-session-id"), sessions, "{style}");
            assert_eq!(last["x-verb"] == "DELETE", sessions, "{style}");
        }

        for (tool, reason) in [
            ("fail", "The tool failed: The office is closed."),
            ("nothing", "It has: add, fail, who."),
        ] {
            let config = json!({ "url": url, "tool": tool });
            let id = workflow(&api, config, json!({ "attempts": 1 })).await;
            let done = run(&api, &id).await;
            assert_eq!(done["run"]["status"], "failed");
            let error = step(&done, "call")["error"].as_str().unwrap();
            assert!(error.contains(reason), "{style}: {error}");
        }
    }
}

#[sqlx::test]
async fn a_login_goes_only_where_it_may_and_is_hidden(db: PgPool) {
    let api = Api::new(db).await;
    let (_, url) = office(ProtocolVersion::KNOWN_VERSIONS, true, false).await;
    let host = url.strip_prefix("http://").unwrap().strip_suffix("/mcp").unwrap();
    let body = json!({ "name": "Office", "kind": "bearer", "field": "", "hosts": host, "secret": SECRET });
    let credential = api.ok("POST", "/api/credentials", body).await["id"].clone();
    let config = json!({ "url": url, "tool": "who", "credential": credential });
    let id = workflow(&api, config, json!({ "attempts": 1 })).await;

    // Neither a run nor the editor can use it without permission.
    let (status, error) = api
        .call("POST", &format!("/api/workflows/{id}/runs"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "credential_not_allowed");
    let ask = json!({ "workflow": id, "url": url, "credential": credential });
    let (status, _) = api.call("POST", "/api/mcp/tools", ask.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let path = format!("/api/credentials/{}/workflows/{id}", credential.as_str().unwrap());
    api.ok("PUT", &path, Value::Null).await;
    let done = run(&api, &id).await;
    assert_eq!(
        step(&done, "call")["output"]["data"],
        "You sent Bearer [hidden]",
        "{done}"
    );
    assert!(!done.to_string().contains(SECRET));

    let tools = api.ok("POST", "/api/mcp/tools", ask).await;
    assert_eq!(tools["tools"][0]["name"], "add");
    assert_eq!(tools["tools"][0]["inputSchema"]["required"], json!(["a", "b"]));
}

#[sqlx::test]
async fn a_tool_whose_answer_was_lost_is_not_called_again_by_itself(db: PgPool) {
    let api = Api::new(db).await;
    let calls = Arc::new(AtomicUsize::new(0));
    // Lists its tools, then breaks the connection in the middle of the answer to a call.
    let broken = async |State(calls): State<Arc<AtomicUsize>>, Json(message): Json<Value>| {
        if message["method"] == "tools/list" {
            let tools = json!([{ "name": "pay", "inputSchema": { "type": "object" } }]);
            let result = json!({ "resultType": "complete", "tools": tools });
            return Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response();
        }
        calls.fetch_add(1, Ordering::SeqCst);
        let events = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n";
        ([("content-type", "text/event-stream")], Body::from(events)).into_response()
    };
    let url = serve(Router::new().fallback(broken).with_state(calls.clone())).await;
    for (repeatable, status, expected) in [(false, "uncertain", 1), (true, "failed", 3)] {
        calls.store(0, Ordering::SeqCst);
        let config = json!({ "url": url, "tool": "pay", "repeatable": repeatable });
        let id = workflow(&api, config, json!({ "attempts": 3, "waitSeconds": 1 })).await;
        let started = api.start(&id).await;
        for _ in 0..3 {
            api.drain().await;
            api.client.sql("UPDATE step SET run_at = now()").await;
        }
        let done = api.run(&started).await;
        assert_eq!(step(&done, "call")["status"], status, "{done}");
        assert_eq!(calls.load(Ordering::SeqCst), expected);
    }
}

#[sqlx::test]
async fn other_addresses_give_a_clear_reason(db: PgPool) {
    let api = Api::new(db).await;
    let website = serve(Router::new().fallback(async || (StatusCode::NOT_FOUND, "Nothing here"))).await;
    let locked = serve(Router::new().fallback(async || StatusCode::UNAUTHORIZED)).await;
    let id = workflow(
        &api,
        json!({ "url": "https://x.example/", "tool": "x" }),
        json!({}),
    )
    .await;
    for (url, reason) in [
        (website.as_str(), "not in the way of an MCP server: Nothing here"),
        (locked.as_str(), "refused the login"),
        ("http://10.0.0.1/mcp", "ALLOWED_PRIVATE_HOSTS"),
        ("nonsense", "not valid"),
    ] {
        let ask = json!({ "workflow": id, "url": url });
        let (status, error) = api.call("POST", "/api/mcp/tools", ask).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let message = error["error"]["message"].as_str().unwrap();
        assert!(message.contains(reason), "{url}: {message}");
    }
}
