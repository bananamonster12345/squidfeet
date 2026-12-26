//! What each type of step does with its input.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{
    definition::{Kind, Method},
    expression::{evaluate, evaluate_test},
};

/// A larger result fails the step. Every step stores its result, and later steps load it.
pub const MAX_OUTPUT_BYTES: usize = 1_000_000;

/// The items of one loop.
pub const MAX_ITEMS: usize = 1_000;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done {
        output: &'static str,
        data: Value,
    },
    /// Finish through `main` with this data after the time has passed.
    Sleep {
        duration: Duration,
        data: Value,
    },
    /// Ask a person. The step then finishes through `approved` or `rejected`.
    Ask {
        message: String,
        data: Value,
    },
    /// Send a request. The step then finishes through `main` or fails.
    Send(Request),
    /// Run the steps after `each` for every item. The step then finishes through `main` or fails.
    Repeat(Vec<Value>),
    /// Call a tool of an MCP server. The step then finishes through `main` or fails.
    Call(ToolCall),
}

#[derive(Debug, PartialEq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
    /// Whether it may be sent again when nobody knows if it arrived.
    pub repeatable: bool,
    pub credential: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct ToolCall {
    pub url: String,
    pub tool: String,
    pub arguments: Value,
    pub repeatable: bool,
    pub credential: Option<String>,
}

/// Runs a step. `scope` holds `input`, `trigger` and `steps` for expressions.
pub fn run(kind: &Kind, scope: &Map<String, Value>) -> Result<Outcome, String> {
    let input = || scope.get("input").cloned().unwrap_or(Value::Null);
    let text = |what: &str, value: &str| match evaluate(&json!(value), scope) {
        Ok(Value::String(text)) => Ok(text),
        Ok(other @ (Value::Number(_) | Value::Bool(_))) => Ok(other.to_string()),
        Ok(_) => Err(format!("The {what} is not text.")),
        Err(e) => Err(format!("The {what} failed: {e}.")),
    };
    let outcome = match kind {
        Kind::Manual { input } => Outcome::Done {
            output: "main",
            // Whoever starts the run can give other data.
            data: match scope.get("trigger") {
                None | Some(Value::Null) => input.clone(),
                Some(data) => data.clone(),
            },
        },
        Kind::Schedule { .. } | Kind::Webhook { .. } => Outcome::Done {
            output: "main",
            data: scope.get("trigger").cloned().unwrap_or(Value::Null),
        },
        Kind::Http {
            method,
            url,
            headers,
            body,
            repeatable,
            credential,
        } => {
            let headers = headers
                .iter()
                .map(|h| {
                    Ok((
                        h.name.trim().to_owned(),
                        text(&format!("header {}", h.name), &h.value)?,
                    ))
                })
                .collect::<Result<_, String>>()?;
            let body = match body.trim() {
                "" => None,
                _ => Some(evaluate(&json!(body), scope).map_err(|e| format!("The body failed: {e}."))?),
            };
            Outcome::Send(Request {
                method: *method,
                url: text("address", url)?.trim().to_owned(),
                headers,
                body,
                repeatable: *repeatable || method.is_idempotent(),
                credential: credential.clone(),
            })
        }
        Kind::Loop { items, .. } => {
            let list = evaluate(&json!(items), scope).map_err(|e| format!("The list failed: {e}."))?;
            let Value::Array(list) = list else {
                return Err("The value to go through is not a list.".into());
            };
            if list.len() > MAX_ITEMS {
                return Err(format!(
                    "The list has {} items. A loop can go through at most {MAX_ITEMS}.",
                    list.len()
                ));
            }
            let list = Value::Array(list);
            check_storable(&list)?;
            match list {
                Value::Array(list) => Outcome::Repeat(list),
                _ => unreachable!("it was made above"),
            }
        }
        Kind::Mcp {
            url,
            tool,
            arguments,
            repeatable,
            credential,
        } => {
            let mut values = Map::new();
            for (name, value) in arguments {
                let value =
                    evaluate(value, scope).map_err(|e| format!("The argument “{name}” failed: {e}."))?;
                values.insert(name.clone(), value);
            }
            Outcome::Call(ToolCall {
                url: text("address", url)?.trim().to_owned(),
                tool: tool.trim().to_owned(),
                arguments: values.into(),
                repeatable: *repeatable,
                credential: credential.clone(),
            })
        }
        Kind::Set { fields } => {
            let mut data = Map::new();
            for field in fields {
                let value =
                    evaluate(&field.value, scope).map_err(|e| format!("Field “{}”: {e}.", field.name))?;
                data.insert(field.name.clone(), value);
            }
            Outcome::Done {
                output: "main",
                data: Value::Object(data),
            }
        }
        Kind::Condition { test } => {
            let passed = evaluate_test(test, scope).map_err(|e| format!("The test failed: {e}."))?;
            Outcome::Done {
                output: if passed { "true" } else { "false" },
                data: input(),
            }
        }
        Kind::Join {} => Outcome::Done {
            output: "main",
            data: input(),
        },
        Kind::Delay { seconds } => Outcome::Sleep {
            duration: Duration::from_secs(*seconds),
            data: input(),
        },
        Kind::Approval { message } => {
            let text = evaluate(&json!(message), scope).map_err(|e| format!("The message failed: {e}."))?;
            Outcome::Ask {
                message: text.as_str().map_or_else(|| text.to_string(), str::to_owned),
                data: input(),
            }
        }
    };
    if let Outcome::Done { data, .. } | Outcome::Sleep { data, .. } | Outcome::Ask { data, .. } = &outcome {
        check_storable(data)?;
    }
    if let Outcome::Ask { message, .. } = &outcome {
        check_storable(&json!(message))?;
    }
    Ok(outcome)
}

/// Refuses data that the database cannot store.
pub fn check_storable(data: &Value) -> Result<(), String> {
    if data.to_string().len() > MAX_OUTPUT_BYTES {
        return Err(format!(
            "The result is larger than {} MB.",
            MAX_OUTPUT_BYTES / 1_000_000
        ));
    }
    if has_null_character(data) {
        return Err("The result contains a null character, which cannot be stored.".into());
    }
    Ok(())
}

/// PostgreSQL refuses this character in JSON.
pub fn has_null_character(data: &Value) -> bool {
    match data {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(has_null_character),
        Value::Object(fields) => fields
            .iter()
            .any(|(k, v)| k.contains('\0') || has_null_character(v)),
        _ => false,
    }
}
