//! The expressions that docs/engine.md shows.

use engine::expression::{evaluate, evaluate_test};
use serde_json::{Map, Value, json};

#[test]
fn documented_expressions_work() {
    let scope = json!({ "input": {
        "salary": 6000, "skills": ["Rust"], "jobs": [{ "city": "SG" }, { "city": "KL" }],
    }});
    let scope: &Map<String, Value> = scope.as_object().unwrap();
    for (text, expected) in [
        ("{{ input.salary * 12 }}", json!(72000)),
        ("Pays {{ input.salary }}", json!("Pays 6000")),
        (
            r#"{{ input.jobs | selectattr("city", "eq", "SG") | list }}"#,
            json!([{ "city": "SG" }]),
        ),
        (r#"{{ input.note | default("none") }}"#, json!("none")),
    ] {
        assert_eq!(evaluate(&json!(text), scope).unwrap(), expected, "{text}");
    }
    assert!(evaluate_test(r#"input.salary >= 5000 and "Rust" in input.skills"#, scope).unwrap());
    assert!(evaluate(&json!("{{ input.note }}"), scope).is_err());
}
