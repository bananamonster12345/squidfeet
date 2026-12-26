use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, StatusCode, header::USER_AGENT, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    app::App,
    error::{AppError, Result},
};

pub const COOKIE: &str = "squidfeet_session";
const ABSOLUTE: Duration = Duration::days(30);

/// Only a hash is stored, so a stolen database does not contain usable session tokens.
pub fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub fn random_hex<const N: usize>() -> String
where
    rand::distr::StandardUniform: rand::distr::Distribution<[u8; N]>,
{
    rand::random::<[u8; N]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub async fn start(app: &App, user: Uuid, ip: &str, headers: &HeaderMap) -> Result<Cookie<'static>> {
    let token = random_hex::<32>();
    let expires = OffsetDateTime::now_utc() + ABSOLUTE;
    let agent = headers
        .get(USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown");
    sqlx::query(
        "INSERT INTO session (token_hash, user_id, expires_at, ip, user_agent) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(hash(&token))
    .bind(user)
    .bind(expires)
    .bind(ip)
    .bind(agent.chars().take(300).collect::<String>())
    .execute(&app.db)
    .await?;
    let mut cookie = cookie(token, app.public.secure);
    cookie.set_expires(expires);
    Ok(cookie)
}

pub fn cookie(value: String, secure: bool) -> Cookie<'static> {
    Cookie::build((COOKIE, value))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Strict)
        .secure(secure)
        .build()
}

/// The signed-in user. As a handler argument, it refuses requests without a valid session.
#[derive(sqlx::FromRow)]
pub struct CurrentUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub session_id: Uuid,
    stale: bool,
}

pub async fn current_user(db: &PgPool, headers: &HeaderMap) -> Result<Option<CurrentUser>> {
    let Some(token) = CookieJar::from_headers(headers)
        .get(COOKIE)
        .map(|c| hash(c.value()))
    else {
        return Ok(None);
    };
    let user: Option<CurrentUser> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, s.id AS session_id,
                s.last_seen_at < now() - interval '1 minute' AS stale
         FROM session s JOIN app_user u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.expires_at > now() AND s.last_seen_at > now() - interval '7 days'",
    )
    .bind(token)
    .fetch_optional(db)
    .await?;
    if let Some(user) = user.as_ref().filter(|u| u.stale) {
        sqlx::query("UPDATE session SET last_seen_at = now() WHERE id = $1")
            .bind(user.session_id)
            .execute(db)
            .await?;
    }
    Ok(user)
}

impl FromRequestParts<App> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        current_user(&app.db, &parts.headers)
            .await?
            .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "not_signed_in", "Sign in to continue."))
    }
}

pub async fn delete_expired(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM session WHERE expires_at < now() OR last_seen_at < now() - interval '7 days'")
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM login_attempt WHERE at < now() - interval '1 day'")
        .execute(db)
        .await?;
    Ok(())
}
