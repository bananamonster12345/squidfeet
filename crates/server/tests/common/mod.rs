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

impl Client {
    pub fn new(db: PgPool) -> Self {
        let app = App {
            db: db.clone(),
            public: Arc::new(PublicAddress::parse(ORIGIN).unwrap()),
            setup_code: CODE.into(),
            web_dir: None,
            started: Instant::now(),
            wake: Arc::default(),
        };
        Self {
            db,
            router: router(app),
        }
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
