//! Running again from a step, and workflows as files.

mod common;

use axum::http::StatusCode;
use common::{Api, definition, step};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn again(api: &Api, run: &str, body: Value) -> String {
    let answer = api.ok("POST", &format!("/api/runs/{run}/replay"), body).await;
    answer["id"].as_str().unwrap().to_owned()
}

fn nodes(last: &str) -> Value {
    json!([
        ["start", "manual", { "input": { "n": 1 } }],
        ["a", "set", { "fields": [{ "name": "v", "value": "{{ input.n + 1 }}" }] }],
        ["side", "set", { "fields": [{ "name": "v", "value": "side" }] }],
        ["ask", "approval", { "message": "Go on with {{ input.v }}?" }],
        ["b", "set", { "fields": [{ "name": "v", "value": last }] }],
        ["no", "set", { "fields": [] }],
        ["end", "join", {}],
    ])
}

fn edges() -> Value {
    json!([
        ["start", "main", "a"],
        ["start", "main", "side"],
        ["a", "main", "ask"],
        ["ask", "approved", "b"],
        ["ask", "rejected", "no"],
        ["b", "main", "end"],
        ["side", "main", "end"],
    ])
}

async fn approve(api: &Api, run: &str) {
    let ask = step(&api.run(run).await, "ask").clone();
    assert_eq!(ask["status"], "waiting");
    assert_eq!(
        api.decide(run, "ask", true, &ask["contentHash"]).await.0,
        StatusCode::OK
    );
    api.drain().await;
}

#[sqlx::test]
async fn a_corrected_step_runs_again_with_the_old_results(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api.workflow(nodes("{{ input.wrong }}"), edges()).await;
    let old = api.start(&workflow).await;
    api.drain().await;
    let (status, answer) = api
        .call("POST", &format!("/api/runs/{old}/replay"), json!({}))
        .await;
    assert_eq!(
        (status, &answer["error"]["code"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("cannot_replay"))
    );
    approve(&api, &old).await;
    assert_eq!(api.run(&old).await["run"]["status"], "failed");

    // The same version fails in the same way. The approval is asked again.
    let same = again(&api, &old, json!({ "from": "b" })).await;
    api.drain().await;
    let run = api.run(&same).await;
    assert_eq!(
        (&run["run"]["trigger"], &run["run"]["replayOf"]),
        (&json!("replay"), &json!(old))
    );
    for (node, reused) in [("start", true), ("a", true), ("side", true), ("ask", false)] {
        assert_eq!(step(&run, node)["reused"], reused, "{node}");
    }
    assert_eq!(step(&run, "a")["output"], json!({ "v": 2 }));
    assert_eq!(
        run["attempts"].as_array().unwrap().len(),
        1,
        "only the approval ran"
    );
    approve(&api, &same).await;
    assert_eq!(api.run(&same).await["run"]["status"], "failed");

    let body = json!({ "name": "Test", "revision": 2, "definition": definition(&nodes("{{ input.v * 100 }}"), &edges()) });
    api.ok("PUT", &format!("/api/workflows/{workflow}"), body).await;
    let fixed = again(&api, &same, json!({ "from": "b", "current": true })).await;
    api.drain().await;
    approve(&api, &fixed).await;
    let run = api.run(&fixed).await;
    assert_eq!(
        (&run["run"]["status"], &run["run"]["version"]),
        (&json!("succeeded"), &json!(2))
    );
    assert_eq!(
        step(&run, "end")["output"],
        json!({ "b": { "v": 200 }, "side": { "v": "side" } })
    );

    // From the beginning, nothing is taken over.
    let whole = again(&api, &fixed, json!({})).await;
    api.drain().await;
    approve(&api, &whole).await;
    let run = api.run(&whole).await;
    assert_eq!(run["run"]["status"], "succeeded");
    assert!(
        run["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["reused"] == false)
    );

    for (from, part) in [("no", "never reached"), ("missing", "does not exist")] {
        // The approval is open again, so whether “no” is reached is decided anew.
        let (status, answer) = api
            .call(
                "POST",
                &format!("/api/runs/{fixed}/replay"),
                json!({ "from": from }),
            )
            .await;
        if from == "no" {
            assert_eq!(status, StatusCode::CREATED);
        } else {
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                answer["error"]["message"].as_str().unwrap().contains(part),
                "{answer}"
            );
        }
    }
}

#[sqlx::test]
async fn a_new_connection_makes_old_results_invalid(db: PgPool) {
    let api = Api::new(db).await;
    let nodes = |test: &str| {
        json!([
            ["start", "manual", { "input": { "n": 1 } }],
            ["which", "condition", { "test": test }],
            ["yes", "set", { "fields": [{ "name": "v", "value": "yes" }] }],
            ["no", "set", { "fields": [{ "name": "v", "value": "no" }] }],
            ["last", "join", {}],
        ])
    };
    let edges = json!([
        ["start", "main", "which"],
        ["which", "true", "yes"],
        ["which", "false", "no"],
        ["yes", "main", "last"],
        ["no", "main", "last"],
    ]);
    let workflow = api.workflow(nodes("true"), edges).await;
    let old = api.start(&workflow).await;
    api.drain().await;
    assert_eq!(
        step(&api.run(&old).await, "last")["output"],
        json!({ "yes": { "v": "yes" } })
    );

    let refused = api
        .call(
            "POST",
            &format!("/api/runs/{old}/replay"),
            json!({ "from": "no" }),
        )
        .await;
    assert!(
        refused.1["error"]["message"]
            .as_str()
            .unwrap()
            .contains("never reached"),
        "{refused:?}"
    );

    // Now “no” is on the way that was taken, so its skipped state must not be used again.
    let edges = json!([
        ["start", "main", "which"],
        ["which", "true", "yes"],
        ["which", "true", "no"],
        ["yes", "main", "last"],
        ["no", "main", "last"],
    ]);
    let body = json!({ "name": "Test", "revision": 2, "definition": definition(&nodes("true"), &edges) });
    api.ok("PUT", &format!("/api/workflows/{workflow}"), body).await;
    let new = again(&api, &old, json!({ "from": "last", "current": true })).await;
    api.drain().await;
    let run = api.run(&new).await;
    assert_eq!(
        step(&run, "last")["output"],
        json!({ "yes": { "v": "yes" }, "no": { "v": "no" } })
    );
    assert_eq!(
        (&step(&run, "yes")["reused"], &step(&run, "no")["reused"]),
        (&json!(true), &json!(false))
    );
}

#[sqlx::test]
async fn a_loop_runs_again_as_a_whole(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(
            json!([
                ["start", "manual", { "input": [1, 2] }],
                ["all", "loop", { "items": "{{ input }}" }],
                ["one", "set", { "fields": [{ "name": "v", "value": "{{ input }}" }] }],
                ["end", "set", { "fields": [{ "name": "n", "value": "{{ input.count }}" }] }],
            ]),
            json!([
                ["start", "main", "all"],
                ["all", "each", "one"],
                ["all", "main", "end"]
            ]),
        )
        .await;
    let old = api.start(&workflow).await;
    api.drain().await;
    let run = api.run(&old).await;
    let item = run["items"][0]["run"].as_str().unwrap();
    for (run, from, message) in [
        (item, Value::Null, "item of a loop"),
        (&old, json!("one"), "Choose the loop step"),
    ] {
        let refused = api
            .call(
                "POST",
                &format!("/api/runs/{run}/replay"),
                json!({ "from": from }),
            )
            .await;
        assert!(
            refused.1["error"]["message"].as_str().unwrap().contains(message),
            "{refused:?}"
        );
    }
    for (from, items) in [("all", 2), ("end", 0)] {
        let new = again(&api, &old, json!({ "from": from })).await;
        api.drain().await;
        let run = api.run(&new).await;
        assert_eq!(run["run"]["status"], "succeeded");
        assert_eq!(step(&run, "end")["output"], json!({ "n": 2 }));
        assert_eq!(run["items"].as_array().unwrap().len(), items);
    }
}

#[sqlx::test]
async fn a_workflow_file_names_credentials_without_secrets(db: PgPool) {
    let api = Api::new(db).await;
    let secret = "planted-secret-value";
    let body = json!({ "name": "Job board", "kind": "bearer", "field": "", "hosts": "example.com", "secret": secret });
    let stored = api.ok("POST", "/api/credentials", body).await;
    let credential = stored["id"].as_str().unwrap().to_owned();
    let http = json!({ "method": "GET", "url": "https://example.com/", "headers": [], "body": "", "repeatable": false, "credential": credential });
    let workflow = api
        .workflow(
            json!([["start", "manual", { "input": {} }], ["get", "http", http]]),
            json!([["start", "main", "get"]]),
        )
        .await;
    api.ok(
        "PUT",
        &format!("/api/credentials/{credential}/workflows/{workflow}"),
        Value::Null,
    )
    .await;

    let file = api
        .ok("GET", &format!("/api/workflows/{workflow}/export"), Value::Null)
        .await;
    let text = file.to_string();
    assert!(
        !text.contains(secret) && !text.contains(&credential) && !text.contains(&workflow),
        "{text}"
    );
    assert_eq!(
        file["definition"]["nodes"][1]["config"]["credential"],
        "Job board"
    );
    assert_eq!(
        file["credentials"],
        json!([{ "name": "Job board", "kind": "bearer", "hosts": ["example.com"] }])
    );

    // The credential with that name is chosen, but the copy may not use it.
    let copy = api.ok("POST", "/api/workflows/import", file.clone()).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let found = api
        .ok("GET", &format!("/api/workflows/{copy}"), Value::Null)
        .await;
    assert_eq!((&found["name"], &found["active"]), (&json!("Test"), &Value::Null));
    assert_eq!(
        found["definition"]["nodes"][1]["config"]["credential"],
        credential.as_str()
    );
    let refused = api
        .call("POST", &format!("/api/workflows/{copy}/runs"), Value::Null)
        .await;
    assert_eq!(refused.1["error"]["code"], "credential_not_allowed");

    // Where it is missing, the message says what to store.
    api.ok("DELETE", &format!("/api/credentials/{credential}"), Value::Null)
        .await;
    let copy = api.ok("POST", "/api/workflows/import", file.clone()).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let refused = api
        .call("POST", &format!("/api/workflows/{copy}/runs"), Value::Null)
        .await;
    assert!(
        refused.1["error"]["message"]
            .as_str()
            .unwrap()
            .contains("needs the credential “Job board”")
    );
    assert_eq!(
        api.ok("GET", &format!("/api/workflows/{copy}/export"), Value::Null)
            .await["definition"],
        file["definition"]
    );

    for (change, value, message) in [
        ("format", json!("n8n"), "not a workflow file"),
        ("version", json!(2), "newer version"),
        ("definition", json!({}), "damaged"),
        ("name", json!("a\u{0}b"), "Check"),
    ] {
        let mut wrong = file.clone();
        wrong[change] = value;
        let refused = api.call("POST", "/api/workflows/import", wrong).await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        assert!(
            message == "Check" || refused.1["error"]["message"].as_str().unwrap().contains(message),
            "{refused:?}"
        );
    }
    let refused = api.call("POST", "/api/workflows/import", json!([1])).await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);
}
