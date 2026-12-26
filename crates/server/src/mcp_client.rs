//! Uses the tools of other MCP servers. See ADR 0013.
//!
//! Each use stands alone: it finds out which protocol the server speaks, reads the list of tools, and then
//! calls one. Listing changes nothing on the server, so everything before the call itself can be repeated.

use std::time::Duration;

use axum::{Json, Router, extract::State, routing::post};
use base64::{Engine, prelude::BASE64_STANDARD};
use engine::{
    definition::Method,
    step::{MAX_OUTPUT_BYTES, ToolCall, check_storable},
};
use reqwest::{
    Response, StatusCode,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use crate::{
    app::{App, VERSION},
    credentials::{self, Login},
    error::{AppError, Body},
    http::{Delivery, Failure, Http, failure, retry_after},
    sessions::Actor,
};

const MODERN: &str = "2026-07-28";
/// The newest comes first.
const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
/// Errors that only a server of the revision 2026-07-28 or later sends.
const MODERN_ERRORS: [i64; 3] = [-32020, -32021, UNSUPPORTED_VERSION];
const UNSUPPORTED_VERSION: i64 = -32022;
const INTERNAL_ERROR: i64 = -32603;

const MAX_PAGES: usize = 50;
/// For one answer of the server. A list of tools with their descriptions can be long.
const MAX_ANSWER_BYTES: usize = 4_000_000;

/// The tools of a server, as it describes them.
pub async fn list(
    http: &Http,
    login: Option<&Login>,
    url: &str,
    limit: Duration,
) -> Result<Vec<Value>, Failure> {
    let mut session = Session::new(http, login, url, limit);
    let tools = session.list().await;
    session.end().await;
    match login {
        None => tools,
        Some(login) => {
            let redactor = login.redactor();
            tools
                .map(|tools| tools.into_iter().map(|t| redactor.value(t)).collect())
                .map_err(|f| f.redacted(&redactor))
        }
    }
}

/// Calls the tool once.
pub async fn call(
    http: &Http,
    login: Option<&Login>,
    call: &ToolCall,
    limit: Duration,
) -> Result<Value, Failure> {
    let mut session = Session::new(http, login, &call.url, limit);
    let result = session.find_and_call(call).await;
    session.end().await;
    match login {
        None => result,
        Some(login) => {
            let redactor = login.redactor();
            result
                .map(|v| redactor.value(v))
                .map_err(|f| f.redacted(&redactor))
        }
    }
}

enum Era {
    Modern,
    Legacy {
        version: String,
        session: Option<HeaderValue>,
    },
}

struct Session<'a> {
    http: &'a Http,
    login: Option<&'a Login>,
    url: &'a str,
    limit: Duration,
    deadline: Instant,
    era: Era,
    last_id: u64,
}

/// What came back for one message.
struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    /// The JSON-RPC answer, if there was one.
    message: Option<Value>,
    text: String,
}

impl Reply {
    fn error_code(&self) -> Option<i64> {
        self.message.as_ref()?["error"]["code"].as_i64()
    }

    fn failure(&self, message: impl Into<String>, permanent: bool) -> Failure {
        Failure {
            delivery: Delivery::Answered(self.status),
            permanent,
            retry_after: retry_after(&self.headers),
            ..Failure::permanent(message)
        }
    }

    /// The result, or the reason why there is none.
    fn result(mut self) -> Result<Value, Failure> {
        if let Some(result) = self
            .message
            .as_mut()
            .and_then(|m| m.get_mut("result"))
            .map(Value::take)
        {
            return Ok(result);
        }
        if matches!(self.status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            let message = format!(
                "The MCP server refused the login ({}). Choose a credential that it accepts. A sign-in with OAuth is not supported yet.",
                self.status
            );
            return Err(self.failure(message, true));
        }
        if let Some(error) = self.message.as_ref().and_then(|m| m.get("error")) {
            let text = shorten(error["message"].as_str().unwrap_or("no reason given"));
            let passing = self.status.is_server_error()
                || self.status == StatusCode::TOO_MANY_REQUESTS
                || self.error_code() == Some(INTERNAL_ERROR);
            return Err(self.failure(format!("The MCP server reported an error: {text}"), !passing));
        }
        let mut message = format!(
            "The address answered {}, but not in the way of an MCP server",
            self.status
        );
        if !self.text.trim().is_empty() {
            message += &format!(": {}", shorten(&self.text));
        }
        let passing = self.status.is_server_error()
            || matches!(
                self.status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT
            );
        Err(self.failure(message, !passing))
    }
}

fn shorten(text: &str) -> String {
    text.trim().chars().take(300).collect()
}

/// Nothing was asked of the tool yet, so another attempt is safe.
fn before_the_call(failure: Failure) -> Failure {
    Failure {
        delivery: Delivery::NotSent,
        ..failure
    }
}

impl<'a> Session<'a> {
    fn new(http: &'a Http, login: Option<&'a Login>, url: &'a str, limit: Duration) -> Self {
        Self {
            http,
            login,
            url,
            limit,
            deadline: Instant::now() + limit,
            era: Era::Modern,
            last_id: 0,
        }
    }

    /// Asks in the newest protocol first. A server that does not know it is started in the older way.
    async fn list(&mut self) -> Result<Vec<Value>, Failure> {
        let first = self.send("tools/list", json!({}), &[]).await?;
        let known = first.error_code().is_some_and(|c| MODERN_ERRORS.contains(&c));
        let is_modern = known
            || first
                .message
                .as_ref()
                .is_some_and(|m| m["result"]["resultType"].is_string());
        // These say nothing about the protocol.
        let other_problem = first.status.is_server_error()
            || matches!(
                first.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
            );
        let speaks_legacy = first.error_code() == Some(UNSUPPORTED_VERSION)
            && first.message.as_ref().is_some_and(|m| {
                let supported = m["error"]["data"]["supported"].as_array();
                supported.is_some_and(|all| all.iter().any(|v| LEGACY.iter().any(|l| v == l)))
            });
        let first = if other_problem || (is_modern && !speaks_legacy) {
            first.result()?
        } else {
            self.initialize().await?;
            self.send("tools/list", json!({}), &[]).await?.result()?
        };

        let mut tools = Vec::new();
        let mut page = first;
        for _ in 0..MAX_PAGES {
            let Value::Array(items) = page["tools"].take() else {
                return Err(Failure::permanent("The MCP server sent no list of tools."));
            };
            // The protocol demands that a tool with wrong header rules is left out.
            tools.extend(items.into_iter().filter(|tool| {
                tool["name"].is_string()
                    && (!matches!(self.era, Era::Modern) || header_rules(&tool["inputSchema"]).is_ok())
            }));
            let Some(cursor) = page["nextCursor"].as_str() else {
                return Ok(tools);
            };
            let params = json!({ "cursor": cursor });
            page = self.send("tools/list", params, &[]).await?.result()?;
        }
        Err(Failure::permanent("The MCP server has too many tools."))
    }

    /// The start of a session in the revisions before 2026-07-28.
    async fn initialize(&mut self) -> Result<(), Failure> {
        self.era = Era::Legacy {
            version: LEGACY[0].into(),
            session: None,
        };
        let params = json!({
            "protocolVersion": LEGACY[0], "capabilities": {},
            "clientInfo": { "name": "squidfeet", "title": "Squidfeet", "version": VERSION },
        });
        let reply = self.send("initialize", params, &[]).await?;
        let session = reply.headers.get("mcp-session-id").cloned();
        let result = reply.result()?;
        let version = result["protocolVersion"].as_str().unwrap_or("").to_owned();
        self.era = Era::Legacy {
            version: version.clone(),
            session,
        };
        if !LEGACY.contains(&version.as_str()) {
            let message =
                format!("The MCP server speaks the protocol version “{version}”, which is not supported.");
            return Err(Failure::permanent(message));
        }
        let body = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let headers = self.headers("notifications/initialized", None);
        let response = self.post(headers, &body).await?;
        if response.status().is_success() {
            return Ok(());
        }
        let message = format!(
            "The MCP server answered {} to the start of the session.",
            response.status()
        );
        Err(Failure {
            permanent: false,
            ..Failure::permanent(message)
        })
    }

    async fn find_and_call(&mut self, call: &ToolCall) -> Result<Value, Failure> {
        let tools = self.list().await.map_err(before_the_call)?;
        let Some(tool) = tools.iter().find(|t| t["name"] == call.tool.as_str()) else {
            let mut names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
            names.truncate(20);
            let message = format!(
                "The MCP server has no tool named “{}”. It has: {}.",
                call.tool,
                names.join(", ")
            );
            return Err(Failure::permanent(message));
        };
        let mut extra = Vec::new();
        if matches!(self.era, Era::Modern) {
            for (path, name) in header_rules(&tool["inputSchema"]).unwrap_or_default() {
                let value = path
                    .iter()
                    .fold(&call.arguments, |value, key| &value[key.as_str()]);
                let text = match value {
                    Value::Null => continue,
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                extra.push((format!("mcp-param-{name}"), text));
            }
        }
        let params = json!({ "name": call.tool, "arguments": call.arguments });
        let reply = self.send("tools/call", params, &extra).await?;
        let status = reply.status;
        read_result(reply.result()?).map_err(|f| Failure {
            delivery: Delivery::Answered(status),
            ..f
        })
    }

    /// Tells a server with sessions that it can forget this one. A failure does not matter.
    async fn end(&self) {
        if let Era::Legacy { session: Some(_), .. } = self.era {
            let limit = Duration::from_secs(5);
            let headers = self.headers("", None);
            let _ = self
                .http
                .open(Method::Delete, self.url, self.login, headers, None, limit)
                .await;
        }
    }

    fn headers(&self, method: &str, tool: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let mut set = |name, value: &str| {
            if let Ok(value) = HeaderValue::from_str(value) {
                headers.insert(HeaderName::from_static(name), value);
            }
        };
        match &self.era {
            Era::Modern => {
                set("mcp-protocol-version", MODERN);
                set("mcp-method", method);
                if let Some(tool) = tool {
                    set("mcp-name", &encode(tool));
                }
            }
            Era::Legacy { version, session } => {
                if method != "initialize" {
                    set("mcp-protocol-version", version);
                }
                if let Some(session) = session {
                    headers.insert(HeaderName::from_static("mcp-session-id"), session.clone());
                }
            }
        }
        headers
    }

    async fn post(&self, headers: HeaderMap, body: &Value) -> Result<Response, Failure> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        self.http
            .open(
                Method::Post,
                self.url,
                self.login,
                headers,
                Some(body.to_string()),
                left,
            )
            .await
            .map_err(|f| self.name_limit(f))
    }

    /// The message about a time limit names what was left of it. The person knows only the whole.
    fn name_limit(&self, failure: Failure) -> Failure {
        if Instant::now() < self.deadline {
            return failure;
        }
        Failure {
            message: format!("No complete answer within {} seconds.", self.limit.as_secs()),
            ..failure
        }
    }

    async fn send(
        &mut self,
        method: &str,
        mut params: Value,
        extra: &[(String, String)],
    ) -> Result<Reply, Failure> {
        let tool = (method == "tools/call").then(|| params["name"].as_str().unwrap_or("").to_owned());
        let mut headers = self.headers(method, tool.as_deref());
        for (name, value) in extra {
            if let (Ok(name), Ok(value)) = (name.parse::<HeaderName>(), encode(value).parse()) {
                headers.insert(name, value);
            }
        }
        if matches!(self.era, Era::Modern) {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientInfo": { "name": "squidfeet", "version": VERSION },
                "io.modelcontextprotocol/clientCapabilities": {},
            });
        }
        self.last_id += 1;
        let body = json!({ "jsonrpc": "2.0", "id": self.last_id, "method": method, "params": params });
        let response = self.post(headers, &body).await?;
        self.receive(response).await.map_err(|f| self.name_limit(f))
    }

    async fn receive(&self, mut response: Response) -> Result<Reply, Failure> {
        let status = response.status();
        let headers = response.headers().clone();
        let kind = headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let streams = kind
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("text/event-stream");
        let mut events = Events::default();
        let mut bytes = Vec::new();
        let mut size = 0;
        // The answer to a call may be lost here, although the tool did its work.
        let broken = |err| failure(&err, Delivery::Unknown, self.limit);
        while let Some(chunk) = response.chunk().await.map_err(broken)? {
            size += chunk.len();
            if size > MAX_ANSWER_BYTES {
                let message = format!("The answer is larger than {} MB.", MAX_ANSWER_BYTES / 1_000_000);
                return Err(Failure {
                    delivery: Delivery::Answered(status),
                    ..Failure::permanent(message)
                });
            }
            if !streams {
                bytes.extend_from_slice(&chunk);
                continue;
            }
            // Notifications about progress can come before the answer.
            for data in events.push(&chunk) {
                if let Some(message) = self.own_answer(&data, false) {
                    return Ok(Reply {
                        status,
                        headers,
                        message: Some(message),
                        text: String::new(),
                    });
                }
            }
        }
        if streams {
            return Err(Failure {
                delivery: Delivery::Unknown,
                permanent: false,
                ..Failure::permanent("The MCP server closed the connection before it answered.")
            });
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(Reply {
            status,
            headers,
            message: self.own_answer(&text, true),
            text,
        })
    }

    /// An error about a request that the server could not read has no ID.
    fn own_answer(&self, text: &str, may_lack_id: bool) -> Option<Value> {
        let message: Value = serde_json::from_str(text).ok()?;
        let ours = message["id"] == self.last_id
            || (may_lack_id && message["id"].is_null() && message["error"].is_object());
        let complete = message.get("result").is_some() || message["error"].is_object();
        (message["jsonrpc"] == "2.0" && ours && complete).then_some(message)
    }
}

/// The output of the step: `data` is the easy form of the answer, and `content` is all of it.
fn read_result(mut result: Value) -> Result<Value, Failure> {
    if result["resultType"] == "input_required" {
        let question = result["inputRequests"]
            .as_object()
            .and_then(|all| all.values().find_map(|r| r["params"]["message"].as_str()))
            .map(|m| format!(": {}", shorten(m)))
            .unwrap_or_default();
        let message = format!(
            "The tool asks a question before it continues{question}. A workflow cannot answer that yet."
        );
        return Err(Failure::permanent(message));
    }
    let content = result["content"].take();
    let texts: Vec<&str> = content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect();
    let text = texts.join("\n");
    let data = match result.get_mut("structuredContent").map(Value::take) {
        Some(data) if !data.is_null() => data,
        _ if text.is_empty() => Value::Null,
        _ => serde_json::from_str(&text).unwrap_or_else(|_| text.clone().into()),
    };
    let output = json!({ "data": data, "content": content });
    check_storable(&output).map_err(|problem| {
        Failure::permanent(if output.to_string().len() > MAX_OUTPUT_BYTES {
            "The answer of the tool is larger than 1 MB.".to_owned()
        } else {
            problem
        })
    })?;
    if result["isError"] == true {
        let reason = if text.is_empty() { "no reason given" } else { &text };
        return Err(Failure {
            permanent: false,
            response: output,
            ..Failure::permanent(format!("The tool failed: {}", shorten(reason)))
        });
    }
    Ok(output)
}

/// Splits a stream of server-sent events. Only their data matters here.
#[derive(Default)]
struct Events {
    line: Vec<u8>,
    data: Vec<String>,
}

impl Events {
    fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut complete = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
            let line = line.strip_suffix('\r').unwrap_or(&line);
            if line.is_empty() {
                if !self.data.is_empty() {
                    complete.push(std::mem::take(&mut self.data).join("\n"));
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data.push(data.strip_prefix(' ').unwrap_or(data).to_owned());
            }
        }
        complete
    }
}

/// Text that does not fit into a header is sent as `=?base64?…?=`.
fn encode(value: &str) -> String {
    let plain = value.bytes().all(|b| (0x20..=0x7e).contains(&b) || b == b'\t')
        && value.trim() == value
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if plain {
        value.to_owned()
    } else {
        format!("=?base64?{}?=", BASE64_STANDARD.encode(value))
    }
}

type HeaderRule = (Vec<String>, String);

/// The arguments that the server wants to see in headers too, marked with `x-mcp-header`. An error means
/// that the marks break the rules of the protocol.
fn header_rules(schema: &Value) -> Result<Vec<HeaderRule>, ()> {
    let mut rules: Vec<HeaderRule> = Vec::new();
    find_rules(schema, Some(&mut Vec::new()), &mut rules)?;
    let mut names: Vec<String> = rules.iter().map(|(_, n)| n.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    if names.len() == rules.len() {
        Ok(rules)
    } else {
        Err(())
    }
}

/// `path` is missing where a mark is not allowed, such as in the items of a list.
fn find_rules(schema: &Value, path: Option<&mut Vec<String>>, rules: &mut Vec<HeaderRule>) -> Result<(), ()> {
    let fields = match schema {
        Value::Object(fields) => fields,
        Value::Array(items) => return items.iter().try_for_each(|item| find_rules(item, None, rules)),
        _ => return Ok(()),
    };
    let mut path = path;
    if let Some(mark) = fields.get("x-mcp-header") {
        let name = mark.as_str().ok_or(())?;
        let simple = matches!(schema["type"].as_str(), Some("string" | "integer" | "boolean"));
        let path = path.as_deref().filter(|p| !p.is_empty()).ok_or(())?;
        if !simple || format!("mcp-param-{name}").parse::<HeaderName>().is_err() || name.is_empty() {
            return Err(());
        }
        rules.push((path.clone(), name.to_owned()));
    }
    for (key, value) in fields {
        match key.as_str() {
            // These hold data and not schemas.
            "x-mcp-header" | "const" | "default" | "enum" | "examples" => {}
            "properties" => {
                for (name, property) in value.as_object().into_iter().flatten() {
                    match path.as_deref_mut() {
                        Some(path) => {
                            path.push(name.clone());
                            find_rules(property, Some(path), rules)?;
                            path.pop();
                        }
                        None => find_rules(property, None, rules)?,
                    }
                }
            }
            "$defs" | "definitions" | "patternProperties" | "dependentSchemas" => {
                for inner in value.as_object().into_iter().flatten().map(|(_, v)| v) {
                    find_rules(inner, None, rules)?;
                }
            }
            _ => find_rules(value, None, rules)?,
        }
    }
    Ok(())
}

// For the editor

pub fn routes() -> Router<App> {
    Router::new().route("/api/mcp/tools", post(show_tools))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// The workflow that needs the tools. It must be allowed to use the credential.
    pub workflow: Uuid,
    pub url: String,
    #[serde(default)]
    pub credential: Option<String>,
}

/// Asks another MCP server for its tools.
pub async fn show_tools(
    State(app): State<App>,
    _: Actor,
    Body(server): Body<Server>,
) -> crate::error::Result<Json<Value>> {
    let refuse = |f: Failure| AppError::new(StatusCode::UNPROCESSABLE_ENTITY, "mcp_server_failed", f.message);
    let url = server.url.trim();
    let address = app.http.check_address(url).map_err(refuse)?;
    let login = match &server.credential {
        None => None,
        Some(id) => Some(
            credentials::open(&app.db, &app.vault, server.workflow, id, &address)
                .await?
                .map_err(refuse)?,
        ),
    };
    let tools = list(&app.http, login.as_ref(), url, Duration::from_secs(20))
        .await
        .map_err(refuse)?;
    let shown: Vec<Value> = tools
        .into_iter()
        .map(|mut tool| {
            json!({
                "name": tool["name"].take(), "title": tool["title"].take(),
                "description": tool["description"].take(), "inputSchema": tool["inputSchema"].take(),
            })
        })
        .collect();
    Ok(Json(json!({ "tools": shown })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_split_wherever_the_chunks_end() {
        let stream = "\u{feff}: hello\r\nid: 1\ndata:\n\nevent: message\r\ndata: {\"a\":\r\ndata: \"é\"}\r\n\r\ndata:x\n\ndata: cut";
        for size in 1..stream.len() {
            let mut events = Events::default();
            let found: Vec<String> = stream
                .as_bytes()
                .chunks(size)
                .flat_map(|c| events.push(c))
                .collect();
            assert_eq!(found, ["", "{\"a\":\n\"é\"}", "x"], "{size}");
        }
    }

    #[test]
    fn header_values_are_encoded_as_in_the_specification() {
        for (value, expected) in [
            ("us-west1", "us-west1"),
            ("Hello, 世界", "=?base64?SGVsbG8sIOS4lueVjA==?="),
            (" padded ", "=?base64?IHBhZGRlZCA=?="),
            ("line1\nline2", "=?base64?bGluZTEKbGluZTI=?="),
            ("=?base64?literal?=", "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="),
        ] {
            assert_eq!(encode(value), expected);
        }
    }

    #[test]
    fn marks_for_headers_are_found_and_checked() {
        let mark = |kind: &str, name: &str| json!({ "type": kind, "x-mcp-header": name });
        let schema = json!({ "type": "object", "properties": {
            "region": mark("string", "Region"),
            "x-mcp-header": { "type": "string" },
            "in": { "type": "object", "properties": { "n": mark("integer", "N") } },
        } });
        let mut rules = header_rules(&schema).unwrap();
        rules.sort();
        assert_eq!(
            rules,
            [
                (vec!["in".to_owned(), "n".to_owned()], "N".to_owned()),
                (vec!["region".to_owned()], "Region".to_owned())
            ]
        );
        for bad in [
            json!({ "properties": { "a": mark("number", "A") } }),
            json!({ "properties": { "a": mark("string", "") } }),
            json!({ "properties": { "a": mark("string", "A b") } }),
            json!({ "properties": { "a": mark("string", "X"), "b": mark("string", "x") } }),
            json!({ "properties": { "a": { "type": "array", "items": mark("string", "A") } } }),
            json!({ "anyOf": [{ "properties": { "a": mark("string", "A") } }] }),
            json!({ "$defs": { "a": mark("string", "A") } }),
            mark("string", "A"),
        ] {
            assert_eq!(header_rules(&bad), Err(()), "{bad}");
        }
    }

    #[test]
    fn the_answer_of_a_tool_gets_an_easy_form() {
        let text = |t: &str| json!([{ "type": "text", "text": t }]);
        for (result, data) in [
            (json!({ "content": text("{\"a\":1}") }), json!({ "a": 1 })),
            (json!({ "content": text("hello") }), json!("hello")),
            (
                json!({ "content": text("x"), "structuredContent": { "b": 2 } }),
                json!({ "b": 2 }),
            ),
            (json!({ "content": [] }), Value::Null),
        ] {
            assert_eq!(read_result(result).unwrap()["data"], data);
        }
        let failed = read_result(json!({ "content": text("no such city"), "isError": true })).unwrap_err();
        assert_eq!(failed.message, "The tool failed: no such city");
        assert_eq!(failed.response["data"], "no such city");
        let asks = json!({ "resultType": "input_required",
            "inputRequests": { "q": { "method": "elicitation/create", "params": { "message": "Which one?" } } } });
        assert!(read_result(asks).unwrap_err().message.contains("Which one?"));
    }
}
