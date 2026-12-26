//! Logins for other services. A secret can be written and used, but never read back.
//!
//! An HTTP step can use a credential only if a person allowed its workflow to, and only for its hosts.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use engine::definition::Definition;
use reqwest::{
    Url,
    header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::App,
    audit::Action,
    error::{AppError, Body, Fields, Result},
    http::Failure,
    sessions::Actor,
    vault::{Redactor, Sealed, Vault},
    workflows::not_found,
};

/// A shorter secret would also match harmless text when it is removed from the data of a run.
const MIN_SECRET: usize = 6;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/credentials", get(list).post(create))
        .route("/api/credentials/{id}", put(replace).delete(remove))
        .route(
            "/api/credentials/{id}/workflows/{workflow}",
            put(allow).delete(disallow),
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Scheme {
    /// `Authorization: Bearer …`
    Bearer,
    /// A header with a name of your choice.
    Header,
    /// A parameter in the address.
    Query,
    /// User name and password.
    Basic,
}

/// Everything that is bound to the secret. Changing any of it in the database makes the secret unreadable.
fn context(id: Uuid, user: Uuid, scheme: Scheme, field: &str, hosts: &[String]) -> Vec<u8> {
    json!([id, user, scheme, field, hosts]).to_string().into_bytes()
}

// Use in a step

/// A credential, ready for one request.
pub struct Login {
    pub name: String,
    scheme: Scheme,
    field: String,
    secret: String,
}

impl Login {
    pub fn redactor(&self) -> Redactor {
        let pair = format!("{}:{}", self.field, self.secret);
        match self.scheme {
            Scheme::Basic => Redactor::new(&[&pair, &self.secret]),
            _ => Redactor::new(&[&self.secret]),
        }
    }

    /// Adds the secret to a request. It replaces a value that the workflow set under the same name.
    pub fn apply(&self, url: &mut Url, headers: &mut HeaderMap) -> Result<(), Failure> {
        let (name, value) = match self.scheme {
            Scheme::Query => {
                let others: Vec<(String, String)> = url
                    .query_pairs()
                    .filter(|(name, _)| *name != self.field)
                    .map(|(name, value)| (name.into_owned(), value.into_owned()))
                    .collect();
                url.query_pairs_mut()
                    .clear()
                    .extend_pairs(others)
                    .append_pair(&self.field, &self.secret);
                return Ok(());
            }
            Scheme::Bearer => (AUTHORIZATION, format!("Bearer {}", self.secret)),
            Scheme::Basic => {
                let pair = BASE64_STANDARD.encode(format!("{}:{}", self.field, self.secret));
                (AUTHORIZATION, format!("Basic {pair}"))
            }
            Scheme::Header => {
                let name = self
                    .field
                    .parse()
                    .map_err(|_| Failure::permanent("The credential has a header name that is not valid."))?;
                (name, self.secret.clone())
            }
        };
        let mut value = HeaderValue::from_str(&value)
            .map_err(|_| Failure::permanent("The credential has characters that a header cannot hold."))?;
        value.set_sensitive(true);
        headers.insert(name, value);
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    user_id: Uuid,
    name: String,
    kind: Scheme,
    field: String,
    hosts: Vec<String>,
    secret: Vec<u8>,
    wrapped_key: Vec<u8>,
    master_key_id: Vec<u8>,
    allowed: bool,
}

/// Decrypts a credential for one request, after checking the permission and the host. `user_of` is the
/// workflow, or one of its runs.
pub async fn open(
    db: &PgPool,
    vault: &Vault,
    user_of: Uuid,
    id: &str,
    url: &Url,
) -> sqlx::Result<Result<Login, Failure>> {
    let refuse = |message: String| Ok(Err(Failure::permanent(message)));
    let row: Option<Row> = sqlx::query_as(
        "UPDATE credential c SET last_used_at = CASE WHEN a.allowed THEN now() ELSE c.last_used_at END FROM (
           SELECT EXISTS (SELECT FROM credential_grant WHERE credential_id = $1
                          AND workflow_id IN ($2, (SELECT workflow_id FROM execution WHERE id = $2))) AS allowed) a
         WHERE c.id = $1
         RETURNING c.user_id, c.name, c.kind, c.field, c.hosts, c.secret, c.wrapped_key, c.master_key_id, a.allowed",
    )
    .bind(id.parse::<Uuid>().unwrap_or_default())
    .bind(user_of)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else {
        return refuse("The credential of this step does not exist any more.".into());
    };
    let name = &row.name;
    if !row.allowed {
        return refuse(format!(
            "This workflow is not allowed to use the credential “{name}”."
        ));
    }
    let host = host_of(url);
    if !row.hosts.contains(&host) {
        let hosts = row.hosts.join(", ");
        return refuse(format!(
            "The credential “{name}” is only for {hosts}, not for {host}."
        ));
    }
    if row.master_key_id != vault.id() {
        return refuse(format!(
            "The credential “{name}” was stored with another master key. Restore that key, or enter the secret again."
        ));
    }
    let context = context(
        id.parse().unwrap_or_default(),
        row.user_id,
        row.kind,
        &row.field,
        &row.hosts,
    );
    let sealed = Sealed {
        secret: row.secret,
        wrapped_key: row.wrapped_key,
    };
    let Some(secret) = vault.open(&context, &sealed) else {
        tracing::error!(
            credential = id,
            "a stored credential was changed outside of Squidfeet"
        );
        return refuse(format!(
            "The credential “{name}” was changed outside of Squidfeet, so it is not used. Enter the secret again."
        ));
    };
    Ok(Ok(Login {
        name: row.name,
        scheme: row.kind,
        field: row.field,
        secret,
    }))
}

/// The host, with the port unless it is the usual one.
fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    url.port()
        .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
}

/// Finds a step whose credential is missing or not allowed, before a run starts.
pub async fn check_allowed(db: &mut PgConnection, workflow: Uuid, definition: &Definition) -> Result<()> {
    for node in &definition.nodes {
        let Some(id) = node.kind.credential() else {
            continue;
        };
        let found: Option<(String, bool)> = sqlx::query_as(
            "SELECT name, EXISTS (SELECT FROM credential_grant WHERE credential_id = $1 AND workflow_id = $2)
             FROM credential WHERE id = $1",
        )
        .bind(id.parse::<Uuid>().unwrap_or_default())
        .bind(workflow)
        .fetch_optional(&mut *db)
        .await?;
        let message = match found {
            Some((_, true)) => continue,
            Some((name, false)) => format!(
                "The step “{}” uses the credential “{name}”, but nobody has allowed this workflow to use it. The owner can do that in the settings of the step.",
                node.name
            ),
            None if id.parse::<Uuid>().is_err() => format!(
                "The step “{}” needs the credential “{id}”. Store it under Credentials, then choose it in the step.",
                node.name
            ),
            None => format!("The credential of the step “{}” does not exist.", node.name),
        };
        return Err(AppError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "credential_not_allowed",
            message,
        ));
    }
    Ok(())
}

// Management

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: Uuid,
    pub name: String,
    pub kind: Scheme,
    pub field: String,
    pub hosts: Vec<String>,
    /// False if it was stored with another master key.
    pub readable: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    /// The workflows that may use it, each with `id` and `name`.
    pub workflows: Value,
}

pub async fn list(State(app): State<App>, actor: Actor) -> Result<Json<Vec<Entry>>> {
    let entries = sqlx::query_as(
        "SELECT c.id, c.name, c.kind, c.field, c.hosts, c.master_key_id = $2 AS readable, c.created_at, c.last_used_at,
                coalesce((SELECT jsonb_agg(jsonb_build_object('id', w.id, 'name', w.name) ORDER BY w.name)
                          FROM credential_grant g JOIN workflow w ON w.id = g.workflow_id
                          WHERE g.credential_id = c.id), '[]') AS workflows
         FROM credential c WHERE c.user_id = $1 ORDER BY c.name, c.created_at",
    )
    .bind(actor.user)
    .bind(app.vault.id())
    .fetch_all(&app.db)
    .await?;
    Ok(Json(entries))
}

/// The secret is part of every change, so that a stolen browser session cannot send a stored secret to a new host.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    name: String,
    kind: Scheme,
    field: String,
    /// Separated by commas or spaces.
    hosts: String,
    secret: String,
}

struct Checked {
    name: String,
    kind: Scheme,
    field: String,
    hosts: Vec<String>,
    secret: String,
}

fn check(input: Input) -> Result<Checked> {
    let mut problems = Fields::new();
    let name = input.name.trim().to_owned();
    if !(1..=60).contains(&name.chars().count()) || name.contains('\0') {
        problems.insert("name", "Enter a name with at most 60 characters.");
    }
    let field = match input.kind {
        Scheme::Bearer => String::new(),
        _ => input.field.trim().to_owned(),
    };
    let printable = |text: &str| !text.chars().any(char::is_control);
    let field_problem = match input.kind {
        Scheme::Bearer => None,
        _ if field.is_empty() || field.len() > 200 || !printable(&field) => {
            Some("Enter it with at most 200 characters.")
        }
        Scheme::Header => match field.parse::<HeaderName>() {
            Ok(name)
                if !["host", "content-length", "transfer-encoding", "connection"]
                    .contains(&name.as_str()) =>
            {
                None
            }
            _ => Some("This is not a header that you can set."),
        },
        Scheme::Basic if field.contains(':') => Some("A user name cannot contain a colon."),
        _ => None,
    };
    if let Some(problem) = field_problem {
        problems.insert("field", problem);
    }
    let mut hosts: Vec<String> = Vec::new();
    for text in input
        .hosts
        .split([',', ' ', '\n'])
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        match read_host(text) {
            Some(host) if hosts.contains(&host) => {}
            Some(host) => hosts.push(host),
            None => drop(problems.insert(
                "hosts",
                "Enter only hosts, such as api.example.com, separated by commas.",
            )),
        }
    }
    if hosts.is_empty() || hosts.len() > 20 {
        problems
            .entry("hosts")
            .or_insert("Enter 1 to 20 hosts that may receive the secret.");
    }
    // Copied keys often end with a line break.
    let secret = match input.kind {
        Scheme::Basic => input.secret,
        _ => input.secret.trim().to_owned(),
    };
    if secret.chars().count() < MIN_SECRET {
        problems.insert(
            "secret",
            "Use at least 6 characters. A shorter secret cannot be hidden reliably.",
        );
    } else if secret.len() > 8_000 || !printable(&secret) {
        problems.insert("secret", "Use at most 8,000 characters, without line breaks.");
    }
    if problems.is_empty() {
        Ok(Checked {
            name,
            kind: input.kind,
            field,
            hosts,
            secret,
        })
    } else {
        Err(AppError::invalid(problems))
    }
}

/// Writes a host as it appears in an address. Pasting a whole address works too.
fn read_host(text: &str) -> Option<String> {
    let address = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let url = Url::parse(&address).ok()?;
    let plain = url.username().is_empty() && url.password().is_none() && !text.contains('*');
    (plain && matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty()))
        .then(|| host_of(&url))
}

async fn create(
    State(app): State<App>,
    actor: Actor,
    Body(input): Body<Input>,
) -> Result<(StatusCode, Json<Value>)> {
    let id = Uuid::new_v4();
    store(&app, &actor, id, input, true).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

/// Keeps the permissions of the workflows.
async fn replace(
    State(app): State<App>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<Input>,
) -> Result<Json<Value>> {
    store(&app, &actor, id, input, false).await?;
    Ok(Json(json!({ "id": id })))
}

async fn store(app: &App, actor: &Actor, id: Uuid, input: Input, new: bool) -> Result<()> {
    let c = check(input)?;
    let context = context(id, actor.user, c.kind, &c.field, &c.hosts);
    let sealed = app.vault.seal(&context, &c.secret).map_err(AppError::internal)?;
    let sql = if new {
        "INSERT INTO credential (id, user_id, name, kind, field, hosts, secret, wrapped_key, master_key_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"
    } else {
        "UPDATE credential SET name = $3, kind = $4, field = $5, hosts = $6, secret = $7, wrapped_key = $8,
                               master_key_id = $9 WHERE id = $1 AND user_id = $2"
    };
    let mut tx = app.db.begin().await?;
    let changed = sqlx::query(sql)
        .bind(id)
        .bind(actor.user)
        .bind(&c.name)
        .bind(c.kind)
        .bind(&c.field)
        .bind(&c.hosts)
        .bind(&sealed.secret)
        .bind(&sealed.wrapped_key)
        .bind(app.vault.id())
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(not_found("credential"));
    }
    let action = if new {
        Action::CredentialCreated
    } else {
        Action::CredentialChanged
    };
    let detail = json!({ "credential": id, "name": c.name, "hosts": c.hosts });
    actor.record(&mut *tx, action, detail).await?;
    Ok(tx.commit().await?)
}

async fn remove(State(app): State<App>, actor: Actor, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let name: Option<String> =
        sqlx::query_scalar("DELETE FROM credential WHERE id = $1 AND user_id = $2 RETURNING name")
            .bind(id)
            .bind(actor.user)
            .fetch_optional(&mut *tx)
            .await?;
    let detail = json!({ "credential": id, "name": name.ok_or_else(|| not_found("credential"))? });
    actor.record(&mut *tx, Action::CredentialDeleted, detail).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

async fn allow(State(app): State<App>, actor: Actor, Path(ids): Path<(Uuid, Uuid)>) -> Result<Json<Value>> {
    set_permission(&app, &actor, ids, true).await
}

async fn disallow(
    State(app): State<App>,
    actor: Actor,
    Path(ids): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>> {
    set_permission(&app, &actor, ids, false).await
}

async fn set_permission(
    app: &App,
    actor: &Actor,
    (credential, workflow): (Uuid, Uuid),
    allowed: bool,
) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    let names: Option<(String, String)> = sqlx::query_as(
        "SELECT c.name, w.name FROM credential c, workflow w WHERE c.id = $1 AND c.user_id = $3 AND w.id = $2 FOR SHARE",
    )
    .bind(credential)
    .bind(workflow)
    .bind(actor.user)
    .fetch_optional(&mut *tx)
    .await?;
    let (name, workflow_name) = names.ok_or_else(|| not_found("credential or workflow"))?;
    let (sql, action) = if allowed {
        (
            "INSERT INTO credential_grant (credential_id, workflow_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            Action::CredentialAllowed,
        )
    } else {
        (
            "DELETE FROM credential_grant WHERE credential_id = $1 AND workflow_id = $2",
            Action::CredentialDisallowed,
        )
    };
    let changed = sqlx::query(sql)
        .bind(credential)
        .bind(workflow)
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() > 0 {
        let detail = json!({ "credential": credential, "name": name, "workflow": workflow, "workflowName": workflow_name });
        actor.record(&mut *tx, action, detail).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_written_in_one_way() {
        for (text, host) in [
            ("API.Example.com", "api.example.com"),
            ("https://api.example.com/v1?x=1", "api.example.com"),
            ("api.example.com:443", "api.example.com"),
            ("api.example.com:8443", "api.example.com:8443"),
            ("http://nas.local:8080/", "nas.local:8080"),
            ("[::1]:80", "[::1]:80"),
        ] {
            assert_eq!(read_host(text).as_deref(), Some(host), "{text}");
        }
        for bad in [
            "*.example.com",
            "user@example.com",
            "ftp://example.com",
            "a b",
            "",
        ] {
            assert_eq!(read_host(bad), None, "{bad}");
        }
    }
}
