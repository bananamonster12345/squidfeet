//! Tests of the HTTP interface. `sqlx::test` gives each test its own empty PostgreSQL database.

use std::{net::SocketAddr, sync::Arc, time::Instant};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderMap, Request, StatusCode, header},
};
use futures::future::join_all;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use squidfeet::{
    app::{App, router},
    auth,
    config::PublicAddress,
    system::MIGRATIONS,
};
use tower::ServiceExt;

const CODE: &str = "aaaaaa-bbbbbb-cccccc-dddddd";
const PASSWORD: &str = "correct horse battery";
const ORIGIN: &str = "http://localhost:8600";

struct Client {
    db: PgPool,
    router: Router,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    json: Value,
}

impl Answer {
    fn cookie(&self) -> String {
        self.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }
    fn code(&self) -> &str {
        self.json["error"]["code"].as_str().unwrap()
    }
}

impl Client {
    fn new(db: PgPool) -> Self {
        let app = App {
            db: db.clone(),
            public: Arc::new(PublicAddress::parse(ORIGIN).unwrap()),
            setup_code: CODE.into(),
            web_dir: None,
            started: Instant::now(),
        };
        Self {
            db,
            router: router(app),
        }
    }

    async fn with_owner(db: PgPool) -> Self {
        let client = Self::new(db);
        assert_eq!(
            client.setup("Owner", CODE, PASSWORD).await.status,
            StatusCode::CREATED
        );
        client
    }

    async fn raw(&self, request: axum::http::request::Builder, body: String) -> Answer {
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

    async fn call(&self, method: &str, path: &str, cookie: &str, body: Value) -> Answer {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost:8600")
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json");
        self.raw(request, body.to_string()).await
    }

    async fn get(&self, path: &str, cookie: &str) -> Answer {
        self.call("GET", path, cookie, Value::Null).await
    }

    async fn setup(&self, username: &str, code: &str, password: &str) -> Answer {
        let body =
            json!({ "code": code, "username": username, "displayName": "The Owner", "password": password });
        self.call("POST", "/api/setup", "", body).await
    }

    async fn login(&self, username: &str, password: &str) -> Answer {
        self.call(
            "POST",
            "/api/auth/login",
            "",
            json!({ "username": username, "password": password }),
        )
        .await
    }

    async fn signed_in(&self) -> String {
        let answer = self.login("owner", PASSWORD).await;
        assert_eq!(answer.status, StatusCode::OK);
        answer.cookie()
    }

    async fn sql(&self, query: &'static str) {
        sqlx::query(query).execute(&self.db).await.unwrap();
    }

    async fn text(&self, query: &'static str) -> String {
        sqlx::query_scalar(query).fetch_one(&self.db).await.unwrap()
    }
}

// Setup

#[sqlx::test]
async fn setup_needs_the_code_and_valid_values(db: PgPool) {
    let c = Client::new(db);
    assert_eq!(c.get("/api/bootstrap", "").await.json["needsSetup"], true);
    let wrong = c.setup("owner", "guess", PASSWORD).await;
    assert_eq!(
        (wrong.status, wrong.code()),
        (StatusCode::FORBIDDEN, "wrong_setup_code")
    );
    let short = c.setup("owner", CODE, "short").await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    assert!(
        short.json["error"]["fields"]["password"]
            .as_str()
            .unwrap()
            .contains("12")
    );
    assert_eq!(
        c.setup("no spaces", CODE, PASSWORD).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(c.setup("Owner", CODE, PASSWORD).await.status, StatusCode::CREATED);
    assert_eq!(
        c.setup("other", CODE, PASSWORD).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(c.get("/api/bootstrap", "").await.json["needsSetup"], false);
}

#[sqlx::test]
async fn simultaneous_setups_create_exactly_one_owner(db: PgPool) {
    let c = Client::new(db);
    let answers = join_all(["one", "two", "three"].map(|name| c.setup(name, CODE, PASSWORD))).await;
    let mut statuses: Vec<_> = answers.iter().map(|a| a.status.as_u16()).collect();
    statuses.sort();
    assert_eq!(statuses, [201, 409, 409]);
    assert_eq!(c.text("SELECT count(*)::text FROM app_user").await, "1");
}

#[sqlx::test]
async fn guessing_the_setup_code_is_limited(db: PgPool) {
    let c = Client::new(db);
    let answers = join_all((0..8).map(|_| c.setup("owner", "guess", PASSWORD))).await;
    assert_eq!(
        answers
            .iter()
            .filter(|a| a.status == StatusCode::TOO_MANY_REQUESTS)
            .count(),
        3
    );
}

// Sign-in

#[sqlx::test]
async fn secrets_are_stored_as_hashes(db: PgPool) {
    let c = Client::with_owner(db).await;
    let cookie = c.signed_in().await;
    assert!(
        c.text("SELECT password_hash FROM app_user")
            .await
            .starts_with("$argon2id$v=19$m=19456,t=2,p=1$")
    );
    let token = cookie.split_once('=').unwrap().1;
    let stored = c
        .text("SELECT string_agg(s::text || convert_from(token_hash, 'LATIN1'), ' ') FROM session s")
        .await;
    assert!(!stored.contains(token));
}

#[sqlx::test]
async fn login_sets_a_protected_cookie(db: PgPool) {
    let c = Client::with_owner(db).await;
    let answer = c.login(" OWNER ", PASSWORD).await;
    let cookie = answer.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
        "{cookie}"
    );
    let boot = c.get("/api/bootstrap", &answer.cookie()).await.json;
    assert_eq!(
        boot["user"],
        json!({ "username": "owner", "displayName": "The Owner" })
    );
}

#[sqlx::test]
async fn a_wrong_password_and_an_unknown_user_get_the_same_answer(db: PgPool) {
    let c = Client::with_owner(db).await;
    let (a, b) = (
        c.login("owner", "wrong password").await,
        c.login("nobody", "wrong password").await,
    );
    assert_eq!(a.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        (a.status, &a.json["error"]["message"]),
        (b.status, &b.json["error"]["message"])
    );
}

#[sqlx::test]
async fn the_sixth_attempt_is_refused_even_with_the_right_password(db: PgPool) {
    let c = Client::with_owner(db).await;
    for _ in 0..5 {
        assert_eq!(
            c.login("owner", "wrong password").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    let blocked = c.login("owner", PASSWORD).await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    let wait: i64 = blocked.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((800..=900).contains(&wait), "{wait}");
    assert_eq!(
        c.text("SELECT action FROM audit_event ORDER BY id DESC LIMIT 1")
            .await,
        "login.throttled"
    );
    c.sql("UPDATE login_attempt SET at = at - interval '15 minutes'")
        .await;
    assert_eq!(c.login("owner", PASSWORD).await.status, StatusCode::OK);
}

#[sqlx::test]
async fn parallel_guesses_cannot_get_past_the_limit(db: PgPool) {
    let c = Client::with_owner(db).await;
    let answers = join_all((0..12).map(|_| c.login("owner", "wrong password"))).await;
    let count = |status| answers.iter().filter(|a| a.status == status).count();
    assert_eq!(
        (
            count(StatusCode::UNAUTHORIZED),
            count(StatusCode::TOO_MANY_REQUESTS)
        ),
        (5, 7)
    );
}

#[sqlx::test]
async fn a_successful_login_resets_the_counter(db: PgPool) {
    let c = Client::with_owner(db).await;
    for _ in 0..4 {
        c.login("owner", "wrong password").await;
    }
    c.signed_in().await;
    assert_eq!(
        c.login("owner", "wrong password").await.status,
        StatusCode::UNAUTHORIZED
    );
}

// Sessions and account

#[sqlx::test]
async fn logout_expiry_and_idling_end_a_session(db: PgPool) {
    let c = Client::with_owner(db).await;
    let cookie = c.signed_in().await;
    let out = c.call("POST", "/api/auth/logout", &cookie, Value::Null).await;
    assert!(
        out.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(
        c.get("/api/sessions", &cookie).await.status,
        StatusCode::UNAUTHORIZED
    );

    for change in [
        "UPDATE session SET expires_at = now() - interval '1 second'",
        "UPDATE session SET last_seen_at = now() - interval '8 days'",
    ] {
        let cookie = c.signed_in().await;
        assert_eq!(c.get("/api/sessions", &cookie).await.status, StatusCode::OK);
        c.sql(change).await;
        assert_eq!(
            c.get("/api/sessions", &cookie).await.status,
            StatusCode::UNAUTHORIZED
        );
    }
}

#[sqlx::test]
async fn another_session_can_be_ended_once(db: PgPool) {
    let c = Client::with_owner(db).await;
    c.sql("DELETE FROM session").await;
    let (a, b) = (c.signed_in().await, c.signed_in().await);
    let list = c.get("/api/sessions", &a).await.json;
    let other = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["current"] == false)
        .unwrap();
    let path = format!("/api/sessions/{}", other["id"].as_str().unwrap());
    assert_eq!(
        c.call("DELETE", &path, &a, Value::Null).await.status,
        StatusCode::OK
    );
    assert_eq!(c.get("/api/sessions", &b).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        c.call("DELETE", &path, &a, Value::Null).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test]
async fn the_display_name_can_be_changed(db: PgPool) {
    let c = Client::with_owner(db).await;
    let cookie = c.signed_in().await;
    let rename =
        |name: &'static str| c.call("PATCH", "/api/account", &cookie, json!({ "displayName": name }));
    assert_eq!(rename(" New name ").await.status, StatusCode::OK);
    assert_eq!(
        c.get("/api/bootstrap", &cookie).await.json["user"]["displayName"],
        "New name"
    );
    assert_eq!(rename(" ").await.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test]
async fn changing_the_password_needs_the_old_one_and_ends_other_sessions(db: PgPool) {
    const NEW: &str = "a brand new password";
    let c = Client::with_owner(db).await;
    let (a, b) = (c.signed_in().await, c.signed_in().await);
    let change = |current: &'static str| {
        c.call(
            "POST",
            "/api/account/password",
            &a,
            json!({ "currentPassword": current, "newPassword": NEW }),
        )
    };
    assert_eq!(change("not the password").await.status, StatusCode::FORBIDDEN);
    assert_eq!(change(PASSWORD).await.status, StatusCode::OK);
    assert_eq!(c.get("/api/sessions", &a).await.status, StatusCode::OK);
    assert_eq!(c.get("/api/sessions", &b).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(c.login("owner", PASSWORD).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(c.login("owner", NEW).await.status, StatusCode::OK);
    let log = c.text("SELECT string_agg(e::text, ' ') FROM audit_event e").await;
    for secret in [PASSWORD, NEW, "not the password"] {
        assert!(!log.contains(secret));
    }
}

#[sqlx::test]
async fn the_recovery_command_replaces_the_password(db: PgPool) {
    let c = Client::new(db);
    assert!(auth::reset_password(&c.db).await.is_err());
    c.setup("owner", CODE, PASSWORD).await;
    let cookie = c.signed_in().await;
    auth::reset_password(&c.db).await.unwrap();
    assert_eq!(
        c.get("/api/sessions", &cookie).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(c.login("owner", PASSWORD).await.status, StatusCode::UNAUTHORIZED);
}

// Requests

#[sqlx::test]
async fn an_unknown_host_is_refused(db: PgPool) {
    let c = Client::new(db);
    for (host, path, status) in [
        ("evil.example:8600", "/api/bootstrap", 421),
        ("127.0.0.1:8600", "/api/bootstrap", 200),
        ("anything", "/api/health/live", 200),
    ] {
        let answer = c
            .raw(
                Request::builder().uri(path).header(header::HOST, host),
                String::new(),
            )
            .await;
        assert_eq!(answer.status, status, "{host}");
    }
}

#[sqlx::test]
async fn a_state_change_needs_our_own_origin(db: PgPool) {
    let c = Client::with_owner(db).await;
    let cookie = c.signed_in().await;
    for origin in [
        Some("https://evil.example"),
        Some("null"),
        Some("http://localhost:9999"),
        None,
    ] {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/auth/logout")
            .header(header::HOST, "localhost:8600")
            .header(header::COOKIE, &cookie);
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        assert_eq!(
            c.raw(request, String::new()).await.status,
            StatusCode::FORBIDDEN,
            "{origin:?}"
        );
    }
    assert_eq!(c.get("/api/sessions", &cookie).await.status, StatusCode::OK);
}

#[sqlx::test]
async fn private_routes_need_a_session(db: PgPool) {
    let c = Client::with_owner(db).await;
    for path in ["/api/system/status", "/api/audit", "/api/sessions"] {
        assert_eq!(c.get(path, "").await.status, StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(
            c.get(path, "squidfeet_session=forged").await.status,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    assert_eq!(c.get("/api/bootstrap", "").await.json["version"], Value::Null);
}

#[sqlx::test]
async fn errors_have_one_shape_and_do_not_repeat_the_input(db: PgPool) {
    let c = Client::new(db);
    let missing = c.get("/api/nope", "").await;
    assert_eq!(
        (missing.status, missing.code()),
        (StatusCode::NOT_FOUND, "not_found")
    );
    assert_eq!(missing.headers["x-content-type-options"], "nosniff");
    assert_eq!(missing.headers[header::CACHE_CONTROL], "no-store");
    assert!(
        missing.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert!(missing.json["error"]["requestId"].is_string());

    let odd = c
        .call("POST", "/api/auth/login", "", json!({ "password": 123_456_789 }))
        .await;
    assert_eq!(odd.status, StatusCode::BAD_REQUEST);
    assert!(!odd.json.to_string().contains("123456789"));
    assert_eq!(
        c.call("PUT", "/api/bootstrap", "", Value::Null).await.code(),
        "method_not_allowed"
    );
    let huge = c.login("owner", &"x".repeat(100_000)).await;
    assert_eq!(huge.status, StatusCode::PAYLOAD_TOO_LARGE);
}

// Health and activity

#[sqlx::test(migrations = false)]
async fn readiness_follows_the_migrations(db: PgPool) {
    let c = Client::new(db);
    assert_eq!(c.get("/api/health/live", "").await.status, StatusCode::OK);
    assert_eq!(
        c.get("/api/health/ready", "").await.status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    MIGRATIONS.run(&c.db).await.unwrap();
    MIGRATIONS.run(&c.db).await.unwrap();
    assert_eq!(c.get("/api/health/ready", "").await.status, StatusCode::OK);
}

#[sqlx::test]
async fn status_reports_measured_checks_and_the_backup_age(db: PgPool) {
    let c = Client::with_owner(db).await;
    let cookie = c.signed_in().await;
    let checks = async || {
        c.get("/api/system/status", &cookie).await.json["checks"]
            .as_array()
            .unwrap()
            .clone()
    };
    let first = checks().await;
    let ids: Vec<_> = first.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["database", "migrations", "clock", "storage", "backup"]);
    assert_eq!(first[4]["value"], "Never");
    c.sql(r#"INSERT INTO audit_event (action, detail) VALUES ('backup.created', '{"file":"x.dump"}')"#)
        .await;
    let fresh = &checks().await[4];
    assert_eq!(
        (&fresh["state"], &fresh["note"]),
        (&json!("ok"), &json!("x.dump"))
    );
    c.sql("UPDATE audit_event SET at = at - interval '9 days'").await;
    assert_eq!(checks().await[4]["state"], "warning");
}

#[sqlx::test]
async fn the_audit_log_is_paged_without_gaps(db: PgPool) {
    let c = Client::with_owner(db).await;
    let cookie = c.signed_in().await;
    c.sql("INSERT INTO audit_event (action) SELECT 'logout' FROM generate_series(1, 30)")
        .await;
    let first = c.get("/api/audit", &cookie).await.json;
    let next = first["next"].as_str().unwrap();
    let second = c.get(&format!("/api/audit?before={next}"), &cookie).await.json;
    assert_eq!(second["next"], Value::Null);
    let mut ids: Vec<i64> = [&first, &second]
        .iter()
        .flat_map(|page| page["events"].as_array().unwrap())
        .map(|e| e["id"].as_str().unwrap().parse().unwrap())
        .collect();
    assert!(ids.is_sorted_by(|a, b| a > b));
    ids.dedup();
    assert_eq!(
        ids.len().to_string(),
        c.text("SELECT count(*)::text FROM audit_event").await
    );
}
