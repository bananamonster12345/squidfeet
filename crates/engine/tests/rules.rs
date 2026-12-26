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

fn repeat() -> Value {
    json!({ "items": "{{ input.list }}" })
}

#[test]
fn a_loop_divides_the_workflow_into_levels() {
    let set = json!({ "fields": [] });
    let d = definition(
        json!([
            start(),
            ["outer", "loop", repeat()],
            ["a", "set", set],
            ["inner", "loop", { "items": "{{ input }}", "parallel": 5 }],
            ["b", "set", set],
            ["c", "set", set],
            ["end", "set", set],
        ]),
        &[
            ("start", "main", "outer"),
            ("outer", "each", "a"),
            ("a", "main", "inner"),
            ("inner", "each", "b"),
            ("inner", "main", "c"),
            ("outer", "main", "end"),
        ],
    );
    assert_eq!(messages(&d), Vec::<String>::new());
    let level = |of: Option<&str>| {
        let part = d.level(of);
        let nodes: Vec<String> = part.nodes.iter().map(|n| n.id.clone()).collect();
        (nodes.join(" "), part.edges.len(), part.ends().join(" "))
    };
    assert_eq!(level(None), ("start outer end".into(), 2, "end".into()));
    assert_eq!(level(Some("outer")), ("outer a inner c".into(), 3, "c".into()));
    assert_eq!(level(Some("inner")), ("inner b".into(), 1, "b".into()));
}

#[test]
fn mistakes_in_loops_are_reported() {
    let set = json!({ "fields": [] });
    let empty = definition(
        json!([start(), ["l", "loop", repeat()]]),
        &[("start", "main", "l")],
    );
    assert!(messages(&empty)[0].starts_with("l: Connect a step to “each”"));

    // A step after the loop cannot wait for a step inside it, because that one runs many times.
    let mixed = definition(
        json!([
            start(),
            ["l", "loop", repeat()],
            ["a", "set", set],
            ["j", "join", {}]
        ]),
        &[
            ("start", "main", "l"),
            ("l", "each", "a"),
            ("a", "main", "j"),
            ("l", "main", "j"),
        ],
    );
    assert!(
        messages(&mixed)[0].starts_with("j: The loop “l” repeats this step"),
        "{:?}",
        messages(&mixed)
    );

    let deep = definition(
        json!([
            start(),
            ["l1", "loop", repeat()],
            ["l2", "loop", repeat()],
            ["l3", "loop", repeat()],
            ["l4", "loop", repeat()],
            ["a", "set", set],
        ]),
        &[
            ("start", "main", "l1"),
            ("l1", "each", "l2"),
            ("l2", "each", "l3"),
            ("l3", "each", "l4"),
            ("l4", "each", "a"),
        ],
    );
    assert_eq!(messages(&deep), ["l4: At most 3 loops can be inside each other."]);

    // A circle is reported as such, and does not hang the check.
    let circle = definition(
        json!([start(), ["l", "loop", repeat()], ["a", "join", {}]]),
        &[("start", "main", "a"), ("a", "main", "l"), ("l", "each", "a")],
    );
    assert!(!messages(&circle).is_empty());

    for (config, expected) in [
        (json!({ "items": " " }), "Enter the list"),
        (json!({ "items": "{{ x", "parallel": 1 }), "The list is not valid"),
        (json!({ "items": "{{ x }}", "parallel": 0 }), "Between 1 and 20"),
        (json!({ "items": "{{ x }}", "parallel": 21 }), "Between 1 and 20"),
    ] {
        let d = definition(
            json!([start(), ["l", "loop", config], ["a", "set", set]]),
            &[("start", "main", "l"), ("l", "each", "a")],
        );
        assert!(messages(&d)[0].contains(expected), "{:?}", messages(&d));
    }
}

#[test]
fn a_loop_needs_a_list_of_limited_length() {
    let scope = |list: Value| json!({ "input": { "list": list } }).as_object().unwrap().clone();
    let kind: Kind = serde_json::from_value(json!({ "type": "loop", "config": repeat() })).unwrap();
    assert_eq!(
        run(&kind, &scope(json!([1, "b", null]))),
        Ok(Outcome::Repeat(vec![json!(1), json!("b"), Value::Null]))
    );
    assert_eq!(run(&kind, &scope(json!([]))), Ok(Outcome::Repeat(vec![])));
    assert!(
        run(&kind, &scope(json!("text")))
            .unwrap_err()
            .contains("not a list")
    );
    assert!(
        run(&kind, &scope(json!(vec![1; 1001])))
            .unwrap_err()
            .contains("at most 1000")
    );
}

/// Random trees with loops inside loops. A tree has no joins, so nothing outside leads into a loop.
fn trees() -> impl Strategy<Value = Definition> {
    prop::collection::vec(
        (any::<bool>(), any::<prop::sample::Index>(), any::<bool>()),
        1..20,
    )
    .prop_map(|picks| {
        let mut nodes = vec![start()];
        let mut edges = Vec::new();
        for (i, (is_loop, from, each)) in picks.into_iter().enumerate() {
            let source = &nodes[from.index(nodes.len())];
            let output = if source[1] == "loop" && each {
                "each"
            } else {
                "main"
            };
            edges.push((source[0].as_str().unwrap().to_owned(), output, format!("n{i}")));
            nodes.push(if is_loop {
                json!([format!("n{i}"), "loop", repeat()])
            } else {
                json!([format!("n{i}"), "set", { "fields": [] }])
            });
        }
        let edges: Vec<_> = edges
            .iter()
            .map(|(f, o, t)| (f.as_str(), *o, t.as_str()))
            .collect();
        definition(json!(nodes), &edges)
    })
}

proptest! {
    /// Each step belongs to exactly one level, and each level runs to its end by itself.
    #[test]
    fn levels_share_no_step_and_lose_none(d in trees()) {
        let mut seen = HashSet::new();
        let loops = d.nodes.iter().filter(|n| matches!(n.kind, Kind::Loop { .. })).map(|n| Some(n.id.as_str()));
        for of in std::iter::once(None).chain(loops) {
            let part = d.level(of);
            let first = of.unwrap_or("start");
            let output = |id: &str| if of == Some(id) { "each" } else { "main" };
            let mut progress = HashMap::from([(first.to_owned(), Progress::Done(output(first).into()))]);
            loop {
                let next = advance(&part, &progress);
                prop_assert!(next.skipped.is_empty());
                if next.ready.is_empty() { break; }
                progress.extend(next.ready.into_iter().map(|id| (id, Progress::Done("main".into()))));
            }
            prop_assert_eq!(progress.len(), part.nodes.len());
            for node in part.nodes.iter().filter(|n| of != Some(n.id.as_str())) {
                prop_assert!(seen.insert(node.id.clone()));
            }
        }
        prop_assert_eq!(seen.len(), d.nodes.len());
    }
}
