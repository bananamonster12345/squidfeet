use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{cron, expression};

pub const MAX_NODES: usize = 200;
pub const MAX_DELAY_SECONDS: u64 = 30 * 24 * 3600;

/// A workflow as drawn on the canvas. It may be incomplete: [`Definition::problems`] says what is missing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub schema_version: SchemaVersion,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// Version 1 is the only one. Another number is refused when the JSON is read.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct SchemaVersion;

impl TryFrom<u8> for SchemaVersion {
    type Error = String;
    fn try_from(n: u8) -> Result<Self, String> {
        if n == 1 {
            Ok(Self)
        } else {
            Err(format!("schema version {n} is not supported"))
        }
    }
}

impl From<SchemaVersion> for u8 {
    fn from(_: SchemaVersion) -> u8 {
        1
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Expressions use it, as in `steps.fetch_jobs`.
    pub id: String,
    pub name: String,
    pub position: Position,
    #[serde(flatten)]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Policy::is_default")]
    pub policy: Policy,
}

/// What happens when the step does not succeed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Policy {
    /// How often the step may fail before it counts as failed. 1 means that it is not repeated.
    pub attempts: u32,
    /// The pause before the first repetition. It doubles each time.
    pub wait_seconds: u64,
    pub timeout_seconds: u64,
    pub on_error: OnError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnError {
    /// The run fails.
    Stop,
    /// The run continues on the output `error`.
    Continue,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            attempts: 1,
            wait_seconds: 10,
            timeout_seconds: 30,
            on_error: OnError::Stop,
        }
    }
}

impl Policy {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The pause after the given number of failures.
    pub fn pause(&self, failures: u32) -> u64 {
        self.wait_seconds
            .saturating_mul(1 << failures.saturating_sub(1).min(20))
            .min(3600)
    }

    fn problem(&self) -> Option<&'static str> {
        if !(1..=10).contains(&self.attempts) {
            Some("The number of attempts must be between 1 and 10.")
        } else if !(1..=3600).contains(&self.wait_seconds) {
            Some("The pause must be between 1 second and 1 hour.")
        } else if !(1..=300).contains(&self.timeout_seconds) {
            Some("The time limit must be between 1 second and 5 minutes.")
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "config", rename_all = "camelCase")]
pub enum Kind {
    /// The start of a run. Its output is the configured input.
    Manual {
        input: Value,
    },
    /// Starts a run at the times of a cron pattern. Its output is the time that was due.
    Schedule {
        cron: String,
        timezone: String,
    },
    /// Starts a run for each request to a secret address. Its output is the request.
    Webhook {
        /// Used when a person starts the run.
        sample: Value,
    },
    /// Builds an object from the fields.
    Set {
        fields: Vec<Field>,
    },
    /// Passes its input on through `true` or `false`.
    Condition {
        test: String,
    },
    /// Waits until every branch that is still active has arrived.
    Join {},
    Delay {
        seconds: u64,
    },
    /// Stops until a person approves or rejects the exact content shown.
    Approval {
        message: String,
    },
    /// Sends one request to another service.
    Http {
        method: Method,
        url: String,
        #[serde(default)]
        headers: Vec<Header>,
        /// Text, usually JSON. Empty means that there is no body.
        #[serde(default)]
        body: String,
        /// The person states that sending the request twice does no harm.
        #[serde(default)]
        repeatable: bool,
        /// The ID of the credential that the request needs. The definition never holds the secret.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credential: Option<String>,
    },
    /// Calls one tool of another MCP server.
    Mcp {
        url: String,
        tool: String,
        /// An object, whose texts can hold expressions.
        #[serde(default)]
        arguments: Map<String, Value>,
        /// The person states that calling the tool twice does no harm.
        #[serde(default)]
        repeatable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credential: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    /// HTTP defines that repeating these has the same effect as sending them once (RFC 9110, section 9.2.2).
    pub fn is_idempotent(self) -> bool {
        !matches!(self, Self::Post | Self::Patch)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: String,
    pub output: String,
    pub to: String,
}

/// A reason why the workflow cannot run yet.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Problem {
    /// Empty when the problem concerns the whole workflow.
    pub node: Option<String>,
    pub message: String,
}

impl Kind {
    pub fn outputs(&self) -> &'static [&'static str] {
        match self {
            Self::Condition { .. } => &["true", "false"],
            Self::Approval { .. } => &["approved", "rejected"],
            _ => &["main"],
        }
    }

    pub fn is_trigger(&self) -> bool {
        matches!(
            self,
            Self::Manual { .. } | Self::Schedule { .. } | Self::Webhook { .. }
        )
    }

    /// Whether the step talks to another service, so that a second attempt can end differently.
    pub fn sends(&self) -> bool {
        matches!(self, Self::Http { .. } | Self::Mcp { .. })
    }

    pub fn credential(&self) -> Option<&str> {
        match self {
            Self::Http { credential, .. } | Self::Mcp { credential, .. } => credential.as_deref(),
            _ => None,
        }
    }

    fn problem(&self) -> Option<String> {
        match self {
            Self::Manual { .. } | Self::Webhook { .. } | Self::Join {} => None,
            Self::Schedule { cron, timezone } => cron::check(cron, timezone).err(),
            Self::Http {
                url, headers, body, ..
            } => {
                if url.trim().is_empty() {
                    return Some("Enter an address.".into());
                }
                if headers.iter().any(|h| h.name.trim().is_empty()) {
                    return Some("A header has no name.".into());
                }
                let parts = [("address", url), ("body", body)].into_iter();
                parts
                    .chain(headers.iter().map(|h| (h.name.as_str(), &h.value)))
                    .find_map(|(what, text)| {
                        let error = expression::check(&Value::from(text.as_str())).err()?;
                        Some(format!("The {what} is not valid: {error}"))
                    })
            }
            Self::Mcp { url, .. } if url.trim().is_empty() => {
                Some("Enter the address of the MCP server.".into())
            }
            Self::Mcp { tool, .. } if tool.trim().is_empty() => Some("Choose a tool.".into()),
            Self::Mcp { url, arguments, .. } => {
                if let Err(e) = expression::check(&Value::from(url.as_str())) {
                    return Some(format!("The address is not valid: {e}"));
                }
                arguments.iter().find_map(|(name, value)| {
                    let error = expression::check(value).err()?;
                    Some(format!("The argument “{name}” is not valid: {error}"))
                })
            }
            Self::Set { fields } => {
                let mut names = HashSet::new();
                fields.iter().find_map(|f| {
                    if f.name.trim().is_empty() {
                        return Some("A field has no name.".into());
                    }
                    if !names.insert(&f.name) {
                        return Some(format!("The field “{}” appears twice.", f.name));
                    }
                    expression::check(&f.value)
                        .err()
                        .map(|e| format!("Field “{}”: {e}", f.name))
                })
            }
            Self::Condition { test } if test.trim().is_empty() => Some("Enter a test.".into()),
            Self::Condition { test } => expression::check_test(test)
                .err()
                .map(|e| format!("The test is not valid: {e}")),
            Self::Delay { seconds } if !(1..=MAX_DELAY_SECONDS).contains(seconds) => {
                Some("The delay must be between 1 second and 30 days.".into())
            }
            Self::Delay { .. } => None,
            Self::Approval { message } if message.trim().is_empty() => {
                Some("Write what the person approves.".into())
            }
            Self::Approval { message } => expression::check(&Value::from(message.as_str()))
                .err()
                .map(|e| format!("The message is not valid: {e}")),
        }
    }
}

impl Node {
    pub fn has_output(&self, name: &str) -> bool {
        self.kind.outputs().contains(&name) || (name == "error" && self.policy.on_error == OnError::Continue)
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Definition {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn trigger(&self) -> Option<&Node> {
        self.nodes.iter().find(|n| n.kind.is_trigger())
    }

    pub fn incoming<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Edge> {
        self.edges.iter().filter(move |e| e.to == id)
    }

    /// An empty list means that the workflow can run.
    pub fn problems(&self) -> Vec<Problem> {
        let mut found = Vec::new();
        let mut add = |node: Option<&str>, message: String| {
            found.push(Problem {
                node: node.map(str::to_owned),
                message,
            });
        };

        if self.nodes.len() > MAX_NODES {
            add(None, format!("A workflow can have at most {MAX_NODES} steps."));
            return found;
        }
        let mut nodes = HashMap::new();
        for node in &self.nodes {
            if !valid_id(&node.id) {
                add(
                    Some(&node.id),
                    "The ID must start with a letter and use only a-z, 0-9 and _.".into(),
                );
            }
            if nodes.insert(node.id.as_str(), node).is_some() {
                add(Some(&node.id), format!("Two steps have the ID “{}”.", node.id));
            }
        }
        match self.nodes.iter().filter(|n| n.kind.is_trigger()).count() {
            0 => add(None, "The workflow needs a start step.".into()),
            1 => {}
            _ => add(None, "The workflow can have only one start step.".into()),
        }

        let mut seen = HashSet::new();
        for edge in &self.edges {
            let (Some(from), Some(_)) = (nodes.get(edge.from.as_str()), nodes.get(edge.to.as_str())) else {
                add(
                    None,
                    format!(
                        "A connection leads to a missing step: {} to {}.",
                        edge.from, edge.to
                    ),
                );
                continue;
            };
            if !from.has_output(&edge.output) {
                add(
                    Some(&edge.from),
                    format!("The step has no output named “{}”.", edge.output),
                );
            }
            if !seen.insert((&edge.from, &edge.output, &edge.to)) {
                add(Some(&edge.from), "The same connection exists twice.".into());
            }
        }

        let cyclic = self.on_cycles();
        for node in &self.nodes {
            let id = Some(node.id.as_str());
            if let Some(problem) = node.kind.problem() {
                add(id, problem);
            }
            if let Some(problem) = node.policy.problem() {
                add(id, problem.into());
            }
            if node.policy.attempts > 1 && !node.kind.sends() {
                add(
                    id,
                    "This step gives the same result each time, so repeating it cannot help.".into(),
                );
            }
            if node.policy.on_error == OnError::Continue && node.kind.is_trigger() {
                add(id, "A start step cannot fail, so it has no error path.".into());
            }
            let incoming = self.incoming(&node.id).count();
            if node.kind.is_trigger() {
                if incoming > 0 {
                    add(id, "Nothing can lead into the start step.".into());
                }
            } else if incoming == 0 {
                add(id, "Nothing leads to this step.".into());
            } else if incoming > 1 && !matches!(node.kind, Kind::Join {}) {
                add(
                    id,
                    "Several connections lead here. Put a Join step in front.".into(),
                );
            }
            if cyclic.contains(node.id.as_str()) {
                add(id, "This step is part of a circle.".into());
            }
        }
        found
    }

    /// Steps that cannot be put in order: removes steps without open predecessors until none is left.
    fn on_cycles(&self) -> HashSet<&str> {
        let mut left: HashSet<&str> = self.nodes.iter().map(|n| n.id.as_str()).collect();
        loop {
            let free: Vec<&str> = left
                .iter()
                .copied()
                .filter(|id| !self.incoming(id).any(|e| left.contains(e.from.as_str())))
                .collect();
            if free.is_empty() {
                return left;
            }
            for id in free {
                left.remove(id);
            }
        }
    }
}
