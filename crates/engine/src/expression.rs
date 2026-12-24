//! Values that are computed from earlier steps, with the MiniJinja language.
//!
//! - `{{ steps.fetch.count }}` alone keeps its type, so a number stays a number.
//! - `Found {{ steps.fetch.count }} jobs` is text.
//! - Anything without braces is used as it is.
//!
//! The language has no access to files, the network or the server's memory. Every instruction and every
//! byte costs fuel, so an expression cannot run or grow without end. See ADR 0004.

use minijinja::{Environment, UndefinedBehavior, value::Serde};
use serde::Deserialize;
use serde_json::{Map, Value};

const FUEL: u64 = 200_000;

fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_fuel(Some(FUEL));
    // A misspelt name is an error, not an empty text that goes unnoticed.
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env
}

/// Without the position, which MiniJinja reports for an internal name.
fn describe(err: &minijinja::Error) -> String {
    match err.kind() {
        minijinja::ErrorKind::OutOfFuel => "the expression needs too much work".into(),
        minijinja::ErrorKind::UndefinedError => match err.detail() {
            Some(detail) => format!("a value does not exist: {detail}"),
            None => "a value does not exist. Check the step ID and the field name".into(),
        },
        kind => err.detail().map_or_else(|| kind.to_string(), str::to_owned),
    }
}

fn has_code(text: &str) -> bool {
    text.contains("{{") || text.contains("{%")
}

/// The inner part if the whole text is one `{{ expression }}`.
fn single(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix("{{")?.strip_suffix("}}")?;
    // Two expressions, or braces inside a quoted text. Rendering as text handles both.
    (!inner.contains("{{") && !inner.contains("}}")).then_some(inner)
}

/// A test may be written with or without braces.
fn bare(test: &str) -> &str {
    single(test).unwrap_or(test)
}

fn walk(value: &Value, visit: &mut impl FnMut(&str) -> Result<Value, String>) -> Result<Value, String> {
    Ok(match value {
        Value::String(text) if has_code(text) => visit(text)?,
        Value::Array(items) => Value::Array(items.iter().map(|v| walk(v, visit)).collect::<Result<_, _>>()?),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| Ok((k.clone(), walk(v, visit)?)))
                .collect::<Result<_, String>>()?,
        ),
        other => other.clone(),
    })
}

/// Finds spelling mistakes before a run. It cannot know whether a value will exist.
pub fn check(value: &Value) -> Result<(), String> {
    let env = environment();
    walk(value, &mut |text| {
        match single(text) {
            Some(expression) => env.compile_expression(expression).map(drop),
            None => env.template_from_str(text).map(drop),
        }
        .map(|()| Value::Null)
        .map_err(|e| describe(&e))
    })
    .map(drop)
}

pub fn check_test(test: &str) -> Result<(), String> {
    environment()
        .compile_expression(bare(test))
        .map(drop)
        .map_err(|e| describe(&e))
}

/// Replaces every expression inside a value.
pub fn evaluate(value: &Value, scope: &Map<String, Value>) -> Result<Value, String> {
    let env = environment();
    let scope = minijinja::Value::from(Serde(scope));
    walk(value, &mut |text| match single(text) {
        Some(expression) => {
            let result = env
                .compile_expression(expression)
                .and_then(|e| e.eval(scope.clone()));
            let result = result.map_err(|e| describe(&e))?;
            if result.is_undefined() {
                return Err("a value does not exist. Check the step ID and the field name".into());
            }
            Value::deserialize(result).map_err(|_| "the result cannot be stored as JSON".into())
        }
        None => env
            .render_str(text, scope.clone())
            .map(Value::from)
            .map_err(|e| describe(&e)),
    })
}

/// A test must give true or false. Counting an empty list as false would hide mistakes.
pub fn evaluate_test(test: &str, scope: &Map<String, Value>) -> Result<bool, String> {
    let value = evaluate(&Value::from(format!("{{{{ {} }}}}", bare(test))), scope)?;
    value.as_bool().ok_or_else(|| {
        format!(
            "the test must give true or false, but it gave {}",
            type_name(&value)
        )
    })
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "nothing",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "a text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::*;

    fn scope() -> Map<String, Value> {
        let scope = json!({ "steps": { "fetch": { "count": 3, "jobs": [
            { "title": "A", "pay": 4000 }, { "title": "B", "pay": 6000 },
        ]}}, "input": { "name": "<Ann>" } });
        scope.as_object().unwrap().clone()
    }

    fn eval(value: Value) -> Result<Value, String> {
        evaluate(&value, &scope())
    }

    #[test]
    fn types_are_kept_and_text_is_filled_in() {
        assert_eq!(eval(json!("{{ steps.fetch.count + 1 }}")), Ok(json!(4)));
        assert_eq!(
            eval(json!(" {{ steps.fetch.jobs[1] }} ")),
            Ok(json!({ "title": "B", "pay": 6000 }))
        );
        assert_eq!(
            eval(json!("Hi {{ input.name }}, {{ steps.fetch.count }} jobs")),
            Ok(json!("Hi <Ann>, 3 jobs"))
        );
        assert_eq!(
            eval(json!("{{ input.name }}{{ steps.fetch.count }}")),
            Ok(json!("<Ann>3"))
        );
        assert_eq!(
            eval(
                json!({ "titles": ["{{ steps.fetch.jobs | selectattr('pay', 'gt', 5000) | map(attribute='title') | list }}"] })
            ),
            Ok(json!({ "titles": [["B"]] })),
        );
        assert_eq!(
            eval(json!(["{ no code }", 5, null])),
            Ok(json!(["{ no code }", 5, null]))
        );
    }

    #[test]
    fn a_misspelt_name_is_an_error() {
        for text in [
            "{{ steps.fech.count }}",
            "{{ steps.fetch.cuont }}",
            "Total: {{ steps.fetch.cuont }}",
        ] {
            assert!(
                eval(json!(text)).unwrap_err().contains("does not exist"),
                "{text}"
            );
        }
        assert!(check(&json!("{{ 1 + }}")).is_err());
        assert!(check(&json!({ "a": ["{% if %}"] })).is_err());
        assert!(check(&json!("{{ anything.at.all }}")).is_ok());
    }

    #[test]
    fn a_test_must_give_true_or_false() {
        assert_eq!(evaluate_test("steps.fetch.count > 2", &scope()), Ok(true));
        assert_eq!(evaluate_test("{{ steps.fetch.count > 5 }}", &scope()), Ok(false));
        assert!(
            evaluate_test("steps.fetch.count", &scope())
                .unwrap_err()
                .contains("a number")
        );
    }

    #[test]
    fn hostile_expressions_stop_quickly() {
        let nested = format!("{{{{ {}1{} }}}}", "(".repeat(20_000), ")".repeat(20_000));
        let start = Instant::now();
        for text in [
            "{{ 'a' * 2000000000 }}",
            "{{ range(99999999) | list }}",
            "{{ '%1999999999s' | format('a') }}",
            "{% for a in range(9999) %}{% for b in range(9999) %}{% for c in range(9999) %}x{% endfor %}{% endfor %}{% endfor %}",
            "{% set x = 'aaaaaaaa' %}{% for i in range(99) %}{% set x = x ~ x %}{% for j in range(9999) %}{{ x }}{% endfor %}{% endfor %}",
            "{{ ('a' * 30000) | replace('a', 'b' * 30000) }}",
            nested.as_str(),
            "{{ ''.__class__.__mro__ }}",
            "{{ [].constructor.constructor('return process')() }}",
            "{% include '/etc/passwd' %}",
        ] {
            assert!(eval(json!(text)).is_err(), "{}", &text[..40.min(text.len())]);
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    }
}
