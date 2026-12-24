//! Which steps start next.
//!
//! A connection is *live* when its source finished and chose that output. It is *dead* when the source
//! chose another output or was skipped. A step starts when none of its incoming connections is undecided
//! and at least one is live. If all are dead, the step is skipped, and so on along the graph. A join
//! therefore never waits for a branch that was not taken.

use std::collections::HashMap;

use crate::definition::{Definition, Edge};

/// What has happened to a step. A step that is missing from the map has not been reached yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Queued, running or waiting.
    Open,
    /// Finished through the named output.
    Done(String),
    Skipped,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Advance {
    pub ready: Vec<String>,
    pub skipped: Vec<String>,
}

enum Signal {
    Undecided,
    Live,
    Dead,
}

fn signal(edge: &Edge, progress: &HashMap<String, Progress>) -> Signal {
    match progress.get(&edge.from) {
        None | Some(Progress::Open) => Signal::Undecided,
        Some(Progress::Done(output)) if *output == edge.output => Signal::Live,
        Some(Progress::Done(_) | Progress::Skipped) => Signal::Dead,
    }
}

/// The steps through whose connections data reaches `id`.
pub fn live_sources<'a>(
    definition: &'a Definition,
    progress: &HashMap<String, Progress>,
    id: &'a str,
) -> Vec<&'a str> {
    let live = definition
        .incoming(id)
        .filter(|e| matches!(signal(e, progress), Signal::Live));
    live.map(|e| e.from.as_str()).collect()
}

/// Returns the steps that can be decided now. `definition` must have no problems.
pub fn advance(definition: &Definition, progress: &HashMap<String, Progress>) -> Advance {
    let mut progress = progress.clone();
    let mut result = Advance::default();
    // A skipped step can decide further steps, so repeat until nothing changes.
    loop {
        let before = progress.len();
        for node in definition.nodes.iter().filter(|n| !n.kind.is_trigger()) {
            if progress.contains_key(&node.id) {
                continue;
            }
            let signals: Vec<_> = definition
                .incoming(&node.id)
                .map(|e| signal(e, &progress))
                .collect();
            if signals.iter().any(|s| matches!(s, Signal::Undecided)) {
                continue;
            }
            if signals.iter().any(|s| matches!(s, Signal::Live)) {
                progress.insert(node.id.clone(), Progress::Open);
                result.ready.push(node.id.clone());
            } else {
                progress.insert(node.id.clone(), Progress::Skipped);
                result.skipped.push(node.id.clone());
            }
        }
        if progress.len() == before {
            return result;
        }
    }
}
