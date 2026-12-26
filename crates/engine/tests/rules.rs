use std::collections::{HashMap, HashSet};

use engine::{
    definition::{Definition, Edge, Kind, Node},
    schedule::{Progress, advance, live_sources},
    step::{Outcome, run},
};
use proptest::prelude::*;
use serde_json::{Value, json};

fn definition(nodes: Value, edges: &[(&str, &str, &str)]) -> Definition {
    let nodes: Vec<Value> = nodes
        .as_array()
        .unwrap()
        .iter()
        .map(|n| json!({ "id": n[0], "name": n[0], "position": { "x": 0, "y": 0 }, "type": n[1], "config": n[2] }))
        .collect();
    let edges: Vec<Value> = edges
        .iter()
        .map(|(from, output, to)| json!({ "from": from, "output": output, "to": to }))
        .collect();
    serde_json::from_value(json!({ "schemaVersion": 1, "nodes": nodes, "edges": edges })).unwrap()
}

fn start() -> Value {
    json!(["start", "manual", { "input": {} }])
}

fn messages(d: &Definition) -> Vec<String> {
    d.problems()
        .into_iter()
        .map(|p| format!("{}: {}", p.node.unwrap_or_default(), p.message))
        .collect()
}

#[test]
fn a_valid_workflow_has_no_problems_and_survives_json() {
    let d = definition(
        json!([start(), ["test", "condition", { "test": "input.x > 1" }], ["a", "delay", { "seconds": 5 }], ["j", "join", {}]]),
        &[
            ("start", "main", "test"),
            ("test", "true", "a"),
            ("test", "false", "j"),
            ("a", "main", "j"),
        ],
    );
    assert_eq!(messages(&d), Vec::<String>::new());
    assert_eq!(
        serde_json::from_value::<Definition>(serde_json::to_value(&d).unwrap()).unwrap(),
        d
    );
    assert!(
        serde_json::from_value::<Definition>(json!({ "schemaVersion": 2, "nodes": [], "edges": [] }))
            .is_err()
    );
}

#[test]
fn mistakes_are_reported_at_the_right_step() {
    let set = |id: &str| json!([id, "set", { "fields": [] }]);
    let cases = [
        (definition(json!([]), &[]), ": The workflow needs a start step."),
        (
            definition(json!([start(), set("a")]), &[]),
            "a: Nothing leads to this step.",
        ),
        (
            definition(json!([start(), set("a"), set("a")]), &[("start", "main", "a")]),
            "a: Two steps have the ID “a”.",
        ),
        (
            definition(json!([start(), set("Bad-Id")]), &[]),
            "Bad-Id: The ID must start with a letter",
        ),
        (
            definition(json!([start(), set("a")]), &[("start", "true", "a")]),
            "start: The step has no output named “true”.",
        ),
        (
            definition(json!([start()]), &[("start", "main", "gone")]),
            ": A connection leads to a missing step",
        ),
        (
            definition(
                json!([start(), set("a"), set("b"), set("c")]),
                &[
                    ("start", "main", "a"),
                    ("start", "main", "b"),
                    ("a", "main", "c"),
                    ("b", "main", "c"),
                ],
            ),
            "c: Several connections lead here.",
        ),
        (
            definition(
                json!([start(), ["a", "join", {}], set("b")]),
                &[("start", "main", "a"), ("a", "main", "b"), ("b", "main", "a")],
            ),
            "b: This step is part of a circle.",
        ),
        (
            definition(
                json!([start(), ["a", "condition", { "test": "1 +" }]]),
                &[("start", "main", "a")],
            ),
            "a: The test is not valid",
        ),
        (
            definition(
                json!([start(), ["a", "delay", { "seconds": 0 }]]),
                &[("start", "main", "a")],
            ),
            "a: The delay must be",
        ),
    ];
    for (definition, expected) in cases {
        let found = messages(&definition);
        assert!(
            found.iter().any(|m| m.starts_with(expected)),
            "expected {expected:?} in {found:?}"
        );
    }
}

#[test]
fn steps_compute_their_outcome() {
    let scope = json!({ "input": { "n": 2 }, "trigger": {}, "steps": {} });
    let run = |kind: Value| {
        run(
            &serde_json::from_value::<Kind>(kind).unwrap(),
            scope.as_object().unwrap(),
        )
    };
    assert_eq!(
        run(
            json!({ "type": "set", "config": { "fields": [{ "name": "double", "value": "{{ input.n * 2 }}" }] } })
        ),
        Ok(Outcome::Done {
            output: "main",
            data: json!({ "double": 4 })
        }),
    );
    assert_eq!(
        run(json!({ "type": "condition", "config": { "test": "input.n > 5" } })),
        Ok(Outcome::Done {
            output: "false",
            data: json!({ "n": 2 })
        }),
    );
    assert_eq!(
        run(json!({ "type": "approval", "config": { "message": "Send {{ input.n }}?" } })),
        Ok(Outcome::Ask {
            message: "Send 2?".into(),
            data: json!({ "n": 2 })
        }),
    );
    let failed =
        run(json!({ "type": "set", "config": { "fields": [{ "name": "x", "value": "{{ input.m }}" }] } }));
    assert!(failed.unwrap_err().contains("Field “x”"));
    let null = run(json!({ "type": "set", "config": { "fields": [{ "name": "x", "value": "\u{0}" }] } }));
    assert!(null.unwrap_err().contains("null character"));
}

/// A random graph without circles: connections only lead to later steps. Conditions choose at random.
fn graphs() -> impl Strategy<Value = (Definition, Vec<bool>, Vec<usize>)> {
    (2usize..14)
        .prop_flat_map(|n| {
            let edges = prop::collection::vec(
                (any::<prop::sample::Index>(), any::<bool>(), any::<bool>()),
                n * 2,
            );
            (
                Just(n),
                prop::collection::vec(any::<bool>(), n),
                edges,
                prop::collection::vec(any::<bool>(), n),
                prop::collection::vec(0usize..100, n),
            )
        })
        .prop_map(|(n, conditions, picks, choices, order)| {
            let id = |i: usize| {
                if i == 0 {
                    "start".to_owned()
                } else {
                    format!("n{i}")
                }
            };
            let nodes = (0..n)
                .map(|i| Node {
                    id: id(i),
                    name: id(i),
                    position: engine::definition::Position { x: 0.0, y: 0.0 },
                    kind: match (i, conditions[i]) {
                        (0, _) => Kind::Manual { input: json!({}) },
                        (_, true) => Kind::Condition { test: "true".into() },
                        (_, false) => Kind::Join {},
                    },
                    policy: Default::default(),
                })
                .collect::<Vec<_>>();
            let mut edges = Vec::<Edge>::new();
            for (k, (from, side, used)) in picks.iter().enumerate() {
                // The first round gives every step a source. The second adds more at random.
                let to = k % n;
                if to == 0 || (k >= n && !used) {
                    continue;
                }
                let from = from.index(to);
                let output = if conditions[from] && from > 0 {
                    if *side { "true" } else { "false" }
                } else {
                    "main"
                };
                let edge = Edge {
                    from: id(from),
                    output: output.into(),
                    to: id(to),
                };
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
            (
                Definition {
                    schema_version: engine::definition::SchemaVersion,
                    nodes,
                    edges,
                },
                choices,
                order,
            )
        })
}

fn chosen(d: &Definition, choices: &[bool], id: &str) -> String {
    let i = d.nodes.iter().position(|n| n.id == id).unwrap();
    match d.nodes[i].kind {
        Kind::Condition { .. } => choices[i].to_string(),
        _ => "main".into(),
    }
}

/// The meaning of a workflow, without any scheduling: a step runs if some running step leads to it.
fn reference(d: &Definition, choices: &[bool]) -> HashSet<String> {
    let mut runs = HashSet::from(["start".to_owned()]);
    for node in &d.nodes[1..] {
        if d.incoming(&node.id)
            .any(|e| runs.contains(&e.from) && chosen(d, choices, &e.from) == e.output)
        {
            runs.insert(node.id.clone());
        }
    }
    runs
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// Whatever order steps finish in, the same steps run, each starts once, and none starts early.
    #[test]
    fn any_order_gives_the_reference_result((d, choices, order) in graphs()) {
        let expected = reference(&d, &choices);
        let mut progress = HashMap::from([("start".to_owned(), Progress::Open)]);
        let mut open = vec!["start".to_owned()];
        let mut started = 1;
        let mut turn = 0;
        while !open.is_empty() {
            let id = open.swap_remove(order[turn % order.len()] % open.len());
            turn += 1;
            progress.insert(id.clone(), Progress::Done(chosen(&d, &choices, &id)));
            let next = advance(&d, &progress);
            for id in next.ready {
                for edge in d.incoming(&id) {
                    prop_assert!(!matches!(progress.get(&edge.from), Some(Progress::Open)));
                }
                prop_assert_eq!(progress.insert(id.clone(), Progress::Open), None);
                open.push(id);
                started += 1;
            }
            for id in next.skipped {
                prop_assert_eq!(progress.insert(id, Progress::Skipped), None);
            }
            prop_assert_eq!(advance(&d, &progress), Default::default());
        }
        let ran: HashSet<_> = progress.iter().filter(|(_, p)| matches!(p, Progress::Done(_))).map(|(id, _)| id.clone()).collect();
        prop_assert_eq!(&ran, &expected);
        prop_assert_eq!(started, expected.len());
        prop_assert_eq!(progress.len(), d.nodes.len());
        for id in ran.iter().filter(|id| *id != "start") {
            prop_assert!(!live_sources(&d, &progress, id).is_empty());
        }
    }
}
