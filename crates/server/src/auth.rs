use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, patch, post},
};
use axum_extra::extract::cookie::CookieJar;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgExecutor, PgPool};
use subtle::ConstantTimeEq;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::{App, ClientIp, VERSION},
    audit::{self, Action},
    error::{AppError, Body, Fields, Result},
    password,
    sessions::{self, CurrentUser, current_user},
    throttle::{clear_attempts, take_attempt},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/setup", post(setup))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/account", patch(update_account))
        .route("/api/account/password", post(change_password))
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/{id}", delete(end_session))
}

pub fn create_setup_code() -> String {
    let hex = sessions::random_hex::<12>();
    [&hex[..6], &hex[6..12], &hex[12..18], &hex[18..]].join("-")
}

fn check_username(name: &str) -> Option<&'static str> {
    let ok = (2..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
    (!ok).then_some("Use 2 to 32 letters, digits, dots, dashes or underscores.")
}

fn check_display_name(name: &str) -> Option<&'static str> {
    match name.chars().count() {
        0 => Some("Enter a name."),
        1..=80 => None,
        _ => Some("Use at most 80 characters."),
    }
}

fn check_new_password(password: &str) -> Option<&'static str> {
    match password.chars().count() {
        0..12 => Some("Use at least 12 characters."),
        12..=200 => None,
        _ => Some("Use at most 200 characters."),
    }
}

fn validate(checks: &[(&'static str, Option<&'static str>)]) -> Result<()> {
    let fields: Fields = checks
        .iter()
        .filter_map(|(name, problem)| problem.map(|p| (*name, p)))
        .collect();
    if fields.is_empty() {
        Ok(())
    } else {
        Err(AppError::invalid(fields))
    }
}

async fn owner_exists(db: impl PgExecutor<'_>) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM app_user)")
        .fetch_one(db)
        .await
}

fn already_set_up() -> AppError {
    AppError::new(
        StatusCode::CONFLICT,
        "already_set_up",
        "The owner account already exists. Sign in instead.",
    )
}

async fn bootstrap(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    let user = current_user(&app.db, &headers).await?;
    let needs_setup = user.is_none() && !owner_exists(&app.db).await?;
    Ok(Json(json!({
        "needsSetup": needs_setup,
        // The version helps an attacker choose an exploit, so only a signed-in user sees it.
        "version": user.as_ref().map(|_| VERSION),
        "user": user.map(|u| json!({ "username": u.username, "displayName": u.display_name })),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Setup {
    code: String,
    username: String,
    display_name: String,
    password: String,
}

async fn setup(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Body(body): Body<Setup>,
) -> Result<(StatusCode, CookieJar, Json<Value>)> {
    let username = body.username.trim().to_lowercase();
    let display_name = body.display_name.trim();
    validate(&[
        ("username", check_username(&username)),
        ("displayName", check_display_name(display_name)),
        ("password", check_new_password(&body.password)),
    ])?;
    if owner_exists(&app.db).await? {
        return Err(already_set_up());
    }
    let key = format!("setup:{ip}");
    take_attempt(&app.db, &key).await?;
    if !bool::from(body.code.trim().as_bytes().ct_eq(app.setup_code.as_bytes())) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "wrong_setup_code",
            "That setup code does not match the one in the server log.",
        ));
    }
    let hash = password::hash(body.password).await?;

    let mut tx = app.db.begin().await?;
    sqlx::query("LOCK TABLE app_user IN EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    if owner_exists(&mut *tx).await? {
        return Err(already_set_up());
    }
    let user: Uuid = sqlx::query_scalar(
        "INSERT INTO app_user (username, display_name, password_hash, role) VALUES ($1, $2, $3, 'owner') RETURNING id",
    )
    .bind(&username)
    .bind(display_name)
    .bind(hash)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Action::OwnerCreated,
        Some(user),
        Some(&ip),
        json!({ "username": username }),
    )
    .await?;
    tx.commit().await?;

    clear_attempts(&app.db, &key).await?;
    let cookie = sessions::start(&app, user, &ip, &headers).await?;
    Ok((
        StatusCode::CREATED,
        CookieJar::new().add(cookie),
        Json(json!({ "ok": true })),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
}

async fn login(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Body(body): Body<Login>,
) -> Result<(CookieJar, Json<Value>)> {
    // Longer names cannot exist, and the limit keeps the audit log small.
    let username: String = body.username.trim().to_lowercase().chars().take(100).collect();
    let tried = json!({ "username": username });
    let key = format!("login:{username}:{ip}");
    if let Err(err) = take_attempt(&app.db, &key).await {
        if err.status == StatusCode::TOO_MANY_REQUESTS {
            audit::record(&app.db, Action::LoginThrottled, None, Some(&ip), tried).await?;
        }
        return Err(err);
    }
    let (id, stored): (Option<Uuid>, Option<String>) =
        sqlx::query_as("SELECT id, password_hash FROM app_user WHERE username = $1")
            .bind(&username)
            .fetch_optional(&app.db)
            .await?
            .unzip();
    let matches = password::verify(stored, body.password).await?;
    let Some(user) = id.filter(|_| matches) else {
        audit::record(&app.db, Action::LoginFailed, None, Some(&ip), tried).await?;
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "wrong_credentials",
            "The username or password is wrong.",
        ));
    };
    clear_attempts(&app.db, &key).await?;
    let cookie = sessions::start(&app, user, &ip, &headers).await?;
    audit::record(&app.db, Action::LoginSucceeded, Some(user), Some(&ip), json!({})).await?;
    Ok((CookieJar::new().add(cookie), Json(json!({ "ok": true }))))
}

async fn logout(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<(CookieJar, Json<Value>)> {
    if let Some(user) = current_user(&app.db, &headers).await? {
        sqlx::query("DELETE FROM session WHERE id = $1")
            .bind(user.session_id)
            .execute(&app.db)
            .await?;
        audit::record(&app.db, Action::Logout, Some(user.id), Some(&ip), json!({})).await?;
    }
    let mut expired = sessions::cookie(String::new(), app.public.secure);
    expired.make_removal();
    Ok((CookieJar::new().add(expired), Json(json!({ "ok": true }))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Account {
    display_name: String,
}

async fn update_account(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    user: CurrentUser,
    Body(body): Body<Account>,
) -> Result<Json<Value>> {
    let name = body.display_name.trim();
    validate(&[("displayName", check_display_name(name))])?;
    let mut tx = app.db.begin().await?;
    sqlx::query("UPDATE app_user SET display_name = $1, updated_at = now() WHERE id = $2")
        .bind(name)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Action::AccountUpdated,
        Some(user.id),
        Some(&ip),
        json!({ "displayName": name }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangePassword {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    user: CurrentUser,
    Body(body): Body<ChangePassword>,
) -> Result<Json<Value>> {
    validate(&[("newPassword", check_new_password(&body.new_password))])?;
    let key = format!("password:{}", user.id);
    take_attempt(&app.db, &key).await?;
    let stored = sqlx::query_scalar("SELECT password_hash FROM app_user WHERE id = $1")
        .bind(user.id)
        .fetch_optional(&app.db)
        .await?;
    if !password::verify(stored, body.current_password).await? {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "wrong_password",
            "The current password is wrong.",
        ));
    }
    clear_attempts(&app.db, &key).await?;
    let hash = password::hash(body.new_password).await?;

    let mut tx = app.db.begin().await?;
    sqlx::query("UPDATE app_user SET password_hash = $1, updated_at = now() WHERE id = $2")
        .bind(hash)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    let ended = sqlx::query("DELETE FROM session WHERE user_id = $1 AND id <> $2")
        .bind(user.id)
        .bind(user.session_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    let detail = json!({ "otherSessionsEnded": ended });
    audit::record(
        &mut *tx,
        Action::PasswordChanged,
        Some(user.id),
        Some(&ip),
        detail.clone(),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(detail))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Session {
    id: Uuid,
    current: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    last_seen_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
    ip: String,
    user_agent: String,
}

async fn list_sessions(State(app): State<App>, user: CurrentUser) -> Result<Json<Vec<Session>>> {
    let sessions = sqlx::query_as(
        "SELECT id, id = $2 AS current, created_at, last_seen_at, expires_at, ip, user_agent
         FROM session WHERE user_id = $1 ORDER BY last_seen_at DESC",
    )
    .bind(user.id)
    .bind(user.session_id)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(sessions))
}

async fn end_session(
    State(app): State<App>,
    ClientIp(ip): ClientIp,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>> {
    let gone = sqlx::query("DELETE FROM session WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.id)
        .execute(&app.db)
        .await?;
    if gone.rows_affected() == 0 {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "That session has already ended.",
        ));
    }
    audit::record(
        &app.db,
        Action::SessionRevoked,
        Some(user.id),
        Some(&ip),
        json!({ "session": id }),
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Recovery for a forgotten password. It needs access to the server, which is the proof of ownership.
pub async fn reset_password(db: &PgPool) -> anyhow::Result<()> {
    let user: Option<(Uuid, String)> = sqlx::query_as("SELECT id, username FROM app_user")
        .fetch_optional(db)
        .await?;
    let Some((id, username)) = user else {
        anyhow::bail!("There is no account yet. Open the app and create one.");
    };
    let password = sessions::random_hex::<12>();
    let hash = password::hash(password.clone())
        .await
        .map_err(|e| anyhow::anyhow!(e.message))?;
    let mut tx = db.begin().await?;
    sqlx::query("UPDATE app_user SET password_hash = $1, updated_at = now() WHERE id = $2")
        .bind(hash)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM session WHERE user_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM login_attempt").execute(&mut *tx).await?;
    audit::record(
        &mut *tx,
        Action::PasswordChanged,
        None,
        None,
        json!({ "via": "reset-password command" }),
    )
    .await?;
    tx.commit().await?;
    println!("New password for {username}: {password}\nSign in and change it under Settings.");
    Ok(())
}
