//! Workflows as files, for sharing and for moving them to another installation.
//!
//! A file names the credentials that its steps need, and never holds their secrets.

use std::collections::BTreeMap;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{get, post},
};
use engine::definition::Definition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as Jsonb;
use uuid::Uuid;

use crate::{
    app::App,
    error::{AppError, Body, Result},
    sessions::Actor,
    workflows::{self, not_found},
};

const FORMAT: &str = "squidfeet-workflow";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/workflows/{id}/export", get(export))
        .route("/api/workflows/import", post(import))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

/// What a person must store on the other installation.
#[derive(Serialize, Deserialize)]
struct Needed {
    name: String,
    kind: String,
    hosts: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct File {
    format: String,
    version: u32,
    name: String,
    definition: Definition,
    #[serde(default)]
    credentials: Vec<Needed>,
}

async fn export(State(app): State<App>, _: Actor, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let row: Option<(String, Jsonb<Definition>)> =
        sqlx::query_as("SELECT name, draft FROM workflow WHERE id = $1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let (name, Jsonb(mut definition)) = row.ok_or_else(|| not_found("workflow"))?;
    let mut needed = BTreeMap::new();
    for credential in definition
        .nodes
        .iter_mut()
        .filter_map(|n| n.kind.credential_mut())
    {
        let found: Option<(String, String, Vec<String>)> =
            sqlx::query_as("SELECT name, kind, hosts FROM credential WHERE id = $1")
                .bind(credential.parse::<Uuid>().unwrap_or_default())
                .fetch_optional(&app.db)
                .await?;
        if let Some((name, kind, hosts)) = found {
            *credential = name.clone();
            needed.insert(name.clone(), Needed { name, kind, hosts });
        }
    }
    Ok(Json(json!(File {
        format: FORMAT.into(),
        version: 1,
        name,
        definition,
        credentials: needed.into_values().collect(),
    })))
}

/// Creates a workflow, which is off. A credential with the same name is chosen, but not allowed: that
/// stays a decision of the person.
async fn import(
    State(app): State<App>,
    actor: Actor,
    Body(file): Body<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    let refuse = |message: String| AppError::new(StatusCode::BAD_REQUEST, "not_a_workflow", message);
    if file["format"] != FORMAT {
        return Err(refuse("This is not a workflow file of Squidfeet.".into()));
    }
    if file["version"] != 1 {
        return Err(refuse(
            "This file comes from a newer version of Squidfeet.".into(),
        ));
    }
    let File {
        name, mut definition, ..
    } = serde_json::from_value(file).map_err(|e| refuse(format!("The file is damaged: {e}.")))?;
    for credential in definition
        .nodes
        .iter_mut()
        .filter_map(|n| n.kind.credential_mut())
    {
        let same: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM credential WHERE user_id = $1 AND name = $2")
                .bind(actor.user)
                .bind(credential.as_str())
                .fetch_all(&app.db)
                .await?;
        if let [only] = same.as_slice() {
            *credential = only.to_string();
        }
    }
    let body = workflows::Create {
        name,
        definition: Some(definition),
    };
    workflows::create(State(app), actor, Body(body)).await
}
