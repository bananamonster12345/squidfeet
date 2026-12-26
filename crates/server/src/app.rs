use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Instant};

use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use sqlx::PgPool;
use tokio::sync::Notify;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};
use tracing::Instrument;
use uuid::Uuid;

use crate::{
    auth,
    config::PublicAddress,
    credentials,
    error::{AppError, REQUEST_ID, Result},
    http::Http,
    keys, mcp, mcp_client, replay, system, transfer, triggers,
    vault::Vault,
    workflows,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone)]
pub struct App {
    pub db: PgPool,
    pub public: Arc<PublicAddress>,
    pub setup_code: Arc<str>,
    pub web_dir: Option<Arc<PathBuf>>,
    pub started: Instant,
    /// Tells the workers that a step may be due.
    pub wake: Arc<Notify>,
    pub vault: Vault,
    pub http: Http,
    pub mcp_limiter: Arc<mcp::Limiter>,
}

/// The address of the direct connection. Forwarding headers are not trusted, because anyone can send them.
pub struct ClientIp(pub String);

impl FromRequestParts<App> for ClientIp {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &App) -> Result<Self> {
        client_ip(parts.extensions.get())
            .map(Self)
            .ok_or_else(|| AppError::internal("no connection address"))
    }
}

fn client_ip(info: Option<&ConnectInfo<SocketAddr>>) -> Option<String> {
    info.map(|ConnectInfo(address)| address.ip().to_canonical().to_string())
}

pub fn router(app: App) -> Router {
    Router::new()
        .merge(auth::routes())
        .merge(system::routes())
        .merge(workflows::routes())
        .merge(replay::routes())
        .merge(transfer::routes())
        .merge(triggers::routes())
        .merge(credentials::routes())
        .merge(keys::routes())
        .merge(mcp::routes())
        .merge(mcp_client::routes())
        .fallback(web_page)
        .method_not_allowed_fallback(async || {
            AppError::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "This address does not support that method.",
            )
        })
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

/// Runs around every request: request ID, address checks, security headers and the access log.
async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    let id = Uuid::new_v4();
    let start = Instant::now();
    let (method, path) = (req.method().clone(), req.uri().path().to_owned());
    let ip = client_ip(req.extensions().get());
    let is_api = path.starts_with("/api/");
    let is_hook = path.starts_with(triggers::HOOKS);
    // The rest of a webhook address is a secret, so it must not reach the log.
    let logged = if is_hook {
        format!("{}…", triggers::HOOKS)
    } else {
        path.clone()
    };
    let span = tracing::info_span!("request", %id);

    let work = async {
        let mut response = match check_address(&app.public, req.method(), &path, req.headers()) {
            Ok(()) => next.run(req).await,
            Err(refused) => refused.into_response(),
        };
        add_headers(
            response.headers_mut(),
            is_api || is_hook || path == mcp::PATH,
            app.public.secure,
        );
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        tracing::info!(%method, path = logged, status = response.status().as_u16(), ms, ip, "request");
        response
    };
    REQUEST_ID.scope(id, work).instrument(span).await
}

fn check_address(public: &PublicAddress, method: &Method, path: &str, headers: &HeaderMap) -> Result<()> {
    let value = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    // A hostile page can point its own domain at 127.0.0.1 (DNS rebinding). The Host header reveals it.
    // Health probes return no data, and they come from inside the container.
    if !path.starts_with("/api/health/") && !public.hosts.contains(value(header::HOST)) {
        return Err(AppError::new(
            StatusCode::MISDIRECTED_REQUEST,
            "unknown_host",
            "This address is not allowed. Set PUBLIC_URL to the address you use.",
        ));
    }
    // Every state change must come from our own pages. A missing Origin is refused, not trusted.
    // Webhooks come from other servers, and their secret address replaces this check.
    // Programs that use the MCP server send no Origin. A browser always sends it, so a wrong one is refused.
    let origin = value(header::ORIGIN);
    let exempt = path.starts_with(triggers::HOOKS)
        || matches!(*method, Method::GET | Method::HEAD)
        || (path == mcp::PATH && !headers.contains_key(header::ORIGIN));
    if !exempt && !public.origins.contains(origin) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "wrong_origin",
            "The request did not come from this application.",
        ));
    }
    Ok(())
}

fn add_headers(headers: &mut HeaderMap, is_api: bool, secure: bool) {
    let mut set = |name, value| headers.insert(name, HeaderValue::from_static(value));
    set(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
    );
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::X_FRAME_OPTIONS, "DENY");
    set(header::REFERRER_POLICY, "no-referrer");
    set(
        HeaderName::from_static("cross-origin-opener-policy"),
        "same-origin",
    );
    set(
        HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    );
    if secure {
        set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
    }
    if is_api {
        set(header::CACHE_CONTROL, "no-store");
    }
}

/// Files of the web interface. Page addresses such as `/settings` are handled in the browser,
/// so they all return `index.html`.
async fn web_page(State(app): State<App>, req: Request) -> Response {
    let not_found = || {
        AppError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Nothing exists at this address.",
        )
        .into_response()
    };
    let Some(dir) = app.web_dir.filter(|_| !req.uri().path().starts_with("/api/")) else {
        return not_found();
    };
    let wants_page = req.method() == Method::GET
        && req
            .headers()
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/html"));
    // Built files have a content hash in their name, so they never change.
    let cache = if req.uri().path().starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    let page = Request::builder()
        .body(axum::body::Body::empty())
        .expect("an empty request is valid");
    let Ok(mut response) = ServeDir::new(&*dir)
        .oneshot(req)
        .await
        .map(IntoResponse::into_response);
    if response.status() == StatusCode::NOT_FOUND {
        if !wants_page {
            return not_found();
        }
        let Ok(index) = ServeFile::new(dir.join("index.html"))
            .oneshot(page)
            .await
            .map(IntoResponse::into_response);
        response = index;
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}
