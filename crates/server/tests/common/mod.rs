//! A client that calls the application without a network.

// Each test file uses only a part of this.
#![allow(dead_code)]

use std::{net::SocketAddr, sync::Arc, time::Instant};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderMap, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use squidfeet::{
    app::{App, router},
    config::PublicAddress,
    http::Http,
    vault::Vault,
    worker::Worker,
};
use tower::ServiceExt;

pub const CODE: &str = "aaaaaa-bbbbbb-cccccc-dddddd";
pub const PASSWORD: &str = "correct horse battery";
pub const ORIGIN: &str = "http://localhost:8600";

pub struct Client {
    pub db: PgPool,
    router: Router,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub json: Value,
}

impl Answer {
    pub fn cookie(&self) -> String {
        self.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }
    pub fn code(&self) -> &str {
        self.json["error"]["code"].as_str().unwrap()
    }
}

fn application(db: PgPool, address: &str) -> Router {
    router(App {
        db,
        public: Arc::new(PublicAddress::parse(address).unwrap()),
        setup_code: CODE.into(),
        web_dir: None,
        started: Instant::now(),
        wake: Arc::default(),
        vault: vault(),
        http: http(),
        mcp_limiter: Arc::default(),
    })
}

impl Client {
    pub fn new(db: PgPool) -> Self {
        let router = application(db.clone(), ORIGIN);
        Self { db, router }
    }

    pub async fn with_owner(db: PgPool) -> Self {
        let client = Self::new(db);
        assert_eq!(
            client.setup("Owner", CODE, PASSWORD).await.status,
            StatusCode::CREATED
        );
        client
    }

    pub async fn raw(&self, request: axum::http::request::Builder, body: String) -> Answer {
        let peer: SocketAddr = "192.0.2.1:5000".parse().unwrap();
        let request = request
            .extension(ConnectInfo(peer))
            .body(Body::from(body))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Answer {
            status,
            headers,
            json: serde_json::from_slice(&bytes).unwrap(),
        }
    }

    pub async fn call(&self, method: &str, path: &str, cookie: &str, body: Value) -> Answer {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost:8600")
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json");
        self.raw(request, body.to_string()).await
    }

    pub async fn get(&self, path: &str, cookie: &str) -> Answer {
        self.call("GET", path, cookie, Value::Null).await
    }

    pub async fn setup(&self, username: &str, code: &str, password: &str) -> Answer {
        let body =
            json!({ "code": code, "username": username, "displayName": "The Owner", "password": password });
        self.call("POST", "/api/setup", "", body).await
    }

    pub async fn login(&self, username: &str, password: &str) -> Answer {
        self.call(
            "POST",
            "/api/auth/login",
            "",
            json!({ "username": username, "password": password }),
        )
        .await
    }

    pub async fn signed_in(&self) -> String {
        let answer = self.login("owner", PASSWORD).await;
        assert_eq!(answer.status, StatusCode::OK);
        answer.cookie()
    }

    pub async fn sql(&self, query: &'static str) {
        sqlx::query(query).execute(&self.db).await.unwrap();
    }

    pub async fn text(&self, query: &'static str) -> String {
        sqlx::query_scalar(query).fetch_one(&self.db).await.unwrap()
    }
}

/// Tests may reach servers on this computer.
pub fn http() -> Http {
    Http::new("127.0.0.1").unwrap()
}

pub fn vault() -> Vault {
    Vault::from_hex(&"0f".repeat(32)).unwrap()
}

/// A signed-in owner.
pub struct Api {
    pub client: Client,
    pub cookie: String,
}

impl Api {
    pub async fn new(db: PgPool) -> Self {
        let client = Client::with_owner(db).await;
        let cookie = client.signed_in().await;
        Self { client, cookie }
    }

    pub async fn call(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let answer = self.client.call(method, path, &self.cookie, body).await;
        (answer.status, answer.json)
    }

    pub async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, json) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {json}");
        json
    }

    /// Creates a workflow from `[id, type, config, policy?]` and `[from, output, to]` lists.
    pub async fn workflow(&self, nodes: Value, edges: Value) -> String {
        let id = self.ok("POST", "/api/workflows", json!({ "name": "Test" })).await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let body = json!({ "name": "Test", "revision": 1, "definition": definition(&nodes, &edges) });
        let saved = self.ok("PUT", &format!("/api/workflows/{id}"), body).await;
        assert_eq!(saved["problems"], json!([]));
        id
    }

    pub async fn start(&self, workflow: &str) -> String {
        let run = self
            .ok("POST", &format!("/api/workflows/{workflow}/runs"), Value::Null)
            .await;
        run["id"].as_str().unwrap().to_owned()
    }

    pub async fn run(&self, id: &str) -> Value {
        self.ok("GET", &format!("/api/runs/{id}"), Value::Null).await
    }

    pub async fn decide(&self, run: &str, node: &str, approve: bool, hash: &Value) -> (StatusCode, Value) {
        let body = json!({ "approve": approve, "contentHash": hash });
        self.call("POST", &format!("/api/runs/{run}/steps/{node}/decision"), body)
            .await
    }

    /// Opens a real port, for clients that need a network.
    pub async fn serve(&self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let app =
            application(self.client.db.clone(), &address).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        address
    }

    pub fn worker(&self) -> Worker {
        Worker::new(self.client.db.clone(), Arc::default(), http(), vault())
    }

    /// Waits until the database has undone the open transaction of a worker that was killed.
    pub async fn wait_for_rollback(&self) {
        let open = "SELECT count(*)::text FROM pg_stat_activity
                    WHERE datname = current_database() AND state LIKE 'idle in transaction%'";
        while self.client.text(open).await != "0" {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }

    /// Works until nothing is due.
    pub async fn drain(&self) {
        let worker = self.worker();
        while worker.run_one().await.unwrap() {}
    }
}

pub fn definition(nodes: &Value, edges: &Value) -> Value {
    let nodes: Vec<Value> = nodes
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let mut node = json!({
                "id": n[0], "name": n[0], "type": n[1], "config": n[2], "position": { "x": 0.0, "y": 0.0 },
            });
            if let Some(policy) = n.get(3) {
                node["policy"] = policy.clone();
            }
            node
        })
        .collect();
    let edges: Vec<Value> = edges
        .as_array()
        .unwrap()
        .iter()
        .map(|e| json!({ "from": e[0], "output": e[1], "to": e[2] }))
        .collect();
    json!({ "schemaVersion": 1, "nodes": nodes, "edges": edges })
}

pub fn step<'a>(run: &'a Value, node: &str) -> &'a Value {
    run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["nodeId"] == node)
        .unwrap_or(&Value::Null)
}
