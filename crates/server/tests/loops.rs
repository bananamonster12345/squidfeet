//! Loops, also inside loops and with a simulated crash at every point.

mod common;

use axum::http::StatusCode;
use common::{Api, http, step, vault};
use serde_json::{Value, json};
use sqlx::PgPool;
use squidfeet::worker::{Stop, Worker};

/// `body` is one step that comes after `each`, and `list` is the input.
async fn simple(api: &Api, list: Value, body: Value, settings: Value, policy: Value) -> String {
    let mut config = json!({ "items": "{{ input }}" });
    config
        .as_object_mut()
        .unwrap()
        .extend(settings.as_object().unwrap().clone());
    api.workflow(
        json!([
            ["start", "manual", { "input": list }],
            ["all", "loop", config, policy],
            body,
            ["end", "join", {}],
        ]),
        json!([
            ["start", "main", "all"],
            ["all", "each", body[0]],
            ["all", "main", "end"]
        ]),
    )
    .await
}

fn set(name: &str, value: &str) -> Value {
    json!([name, "set", { "fields": [{ "name": "v", "value": value }] }])
}

fn item(run: &Value, index: i64) -> (String, String) {
    let items = run["items"].as_array().unwrap();
    let found = items.iter().find(|i| i["index"] == index).unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    (text(&found["run"]), text(&found["status"]))
}

#[sqlx::test]
async fn each_item_runs_once_and_the_results_keep_their_order(db: PgPool) {
    let api = Api::new(db).await;
    let body = set(
        "one",
        "{{ loop.index }}/{{ loop.count }} {{ input.n }} {{ loop.item.n }} {{ trigger | length }}",
    );
    for parallel in [1, 2, 20] {
        let list = json!([{ "n": 5 }, { "n": 6 }, { "n": 7 }]);
        let workflow = simple(
            &api,
            list,
            body.clone(),
            json!({ "parallel": parallel }),
            json!({}),
        )
        .await;
        let id = api.start(&workflow).await;
        futures::future::join_all((0..4).map(|_| api.drain())).await;
        api.drain().await;
        let run = api.run(&id).await;
        assert_eq!(run["run"]["status"], "succeeded");
        assert_eq!(
            step(&run, "all")["output"],
            json!({ "count": 3, "results": [{ "v": "0/3 5 5 3" }, { "v": "1/3 6 6 3" }, { "v": "2/3 7 7 3" }] })
        );
        assert_eq!(
            step(&run, "one"),
            &Value::Null,
            "the repeated step belongs to the items"
        );
        assert_eq!(run["items"].as_array().unwrap().len(), 3);

        // An item is a run with a link to the one above it.
        let one = api.run(&item(&run, 1).0).await;
        assert_eq!(one["run"]["parentId"], id.as_str());
        assert_eq!(
            (&one["run"]["parentNode"], &one["run"]["itemIndex"]),
            (&json!("all"), &json!(1))
        );
        assert_eq!(step(&one, "one")["input"], json!({ "n": 6 }));
    }
    // The list of runs shows only what a person or a trigger started.
    let runs = api.ok("GET", "/api/runs", Value::Null).await;
    assert_eq!(runs.as_array().unwrap().len(), 3);
}

#[sqlx::test]
async fn an_empty_list_and_a_wrong_list(db: PgPool) {
    let api = Api::new(db).await;
    for (list, status, error) in [
        (json!([]), "succeeded", None),
        (json!({ "a": 1 }), "failed", Some("not a list")),
    ] {
        let workflow = simple(&api, list, set("one", "x"), json!({}), json!({})).await;
        let id = api.start(&workflow).await;
        api.drain().await;
        let run = api.run(&id).await;
        assert_eq!(run["run"]["status"], status);
        let all = step(&run, "all");
        match error {
            None => assert_eq!(all["output"], json!({ "count": 0, "results": [] })),
            Some(error) => assert!(all["error"].as_str().unwrap().contains(error)),
        }
    }
}

#[sqlx::test]
async fn no_more_items_are_open_than_allowed(db: PgPool) {
    let api = Api::new(db).await;
    let wait = json!(["one", "delay", { "seconds": 3600 }]);
    let workflow = simple(
        &api,
        json!([1, 2, 3, 4, 5]),
        wait,
        json!({ "parallel": 2 }),
        json!({}),
    )
    .await;
    let id = api.start(&workflow).await;
    for ended in [0, 2, 4] {
        api.drain().await;
        let run = api.run(&id).await;
        assert_eq!(run["run"]["status"], "waiting");
        let items = run["items"].as_array().unwrap();
        assert_eq!(items.len(), (ended + 2).min(5));
        assert_eq!(items.iter().filter(|i| i["status"] == "succeeded").count(), ended);
        api.client
            .sql("UPDATE step SET run_at = now() WHERE status = 'waiting' AND run_at IS NOT NULL")
            .await;
    }
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(step(&run, "all")["output"]["results"], json!([1, 2, 3, 4, 5]));
}

#[sqlx::test]
async fn a_failing_item_ends_the_loop(db: PgPool) {
    let api = Api::new(db).await;
    // The second item fails while the first one waits.
    let nodes = |policy: Value| {
        json!([
            ["start", "manual", { "input": [{ "ok": 1 }, {}, { "ok": 3 }] }],
            ["all", "loop", { "items": "{{ input }}", "parallel": 2 }, policy],
            ["use", "set", { "fields": [{ "name": "v", "value": "{{ input.ok }}" }] }],
            ["pause", "delay", { "seconds": 3600 }],
            ["after", "set", { "fields": [] }],
        ])
    };
    let edges = [
        json!(["start", "main", "all"]),
        json!(["all", "each", "use"]),
        json!(["use", "main", "pause"]),
    ];
    let mut without_after = nodes(json!({}));
    without_after.as_array_mut().unwrap().pop();
    let workflow = api.workflow(without_after, json!(edges)).await;
    let id = api.start(&workflow).await;
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "failed");
    let error = step(&run, "all")["error"].as_str().unwrap();
    assert!(error.starts_with("Item 2 of 3: Field “v”"), "{error}");
    assert_eq!(
        run["items"].as_array().unwrap().len(),
        2,
        "the third item must not start"
    );
    assert_eq!(
        (item(&run, 0).1, item(&run, 1).1),
        ("cancelled".into(), "failed".into())
    );

    let mut edges = edges.to_vec();
    edges.push(json!(["all", "error", "after"]));
    let workflow = api
        .workflow(nodes(json!({ "onError": "continue" })), json!(edges))
        .await;
    let id = api.start(&workflow).await;
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "succeeded");
    assert!(
        step(&run, "after")["input"]["error"]
            .as_str()
            .unwrap()
            .starts_with("Item 2 of 3")
    );
    assert_eq!(item(&run, 0).1, "cancelled");
}

/// A loop in a loop, a branch that not every item takes, and an approval for one item.
async fn nested(api: &Api) -> String {
    api.workflow(
        json!([
            ["start", "manual", { "input": { "teams": [[1, 2], [], [3]], "by": 10 } }],
            ["teams", "loop", { "items": "{{ input.teams }}", "parallel": 2 }],
            ["people", "loop", { "items": "{{ input }}", "parallel": 2 }],
            ["high", "condition", { "test": "input > 1" }],
            ["times", "set", { "fields": [{ "name": "v", "value": "{{ input * trigger.by + loop.outer.index }}" }] }],
            ["sum", "set", { "fields": [{ "name": "v", "value": "{{ input.results | reject(\"none\") | map(attribute=\"v\") | sum }}" }] }],
            ["ask", "approval", { "message": "Take {{ input.v }}?" }],
            ["end", "set", { "fields": [{ "name": "all", "value": "{{ input.results }}" }] }],
        ]),
        json!([
            ["start", "main", "teams"], ["teams", "each", "people"], ["people", "each", "high"],
            ["high", "true", "times"], ["people", "main", "sum"], ["sum", "main", "ask"], ["teams", "main", "end"],
        ]),
    )
    .await
}

fn expected() -> Value {
    json!({ "all": [{ "v": 20 }, { "v": 0 }, { "v": 32 }] })
}

/// Approves whatever waits. Returns false if nothing does.
async fn approve_all(api: &Api, id: &str) -> bool {
    let run = api.run(id).await;
    let mut any = false;
    for i in run["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["status"] == "waiting")
    {
        let of_item = i["run"].as_str().unwrap();
        let ask = step(&api.run(of_item).await, "ask").clone();
        if ask["status"] == "waiting" {
            let (status, answer) = api.decide(of_item, "ask", true, &ask["contentHash"]).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            any = true;
        }
    }
    any
}

#[sqlx::test]
async fn a_crash_at_any_point_of_a_loop_changes_nothing(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = nested(&api).await;
    let mut kills = 0;
    for checkpoint in std::iter::once(i64::MAX).chain(0..) {
        let id = api.start(&workflow).await;
        let doomed = Worker::doomed(api.client.db.clone(), http(), vault(), checkpoint);
        let mut killed = false;
        for round in 0..400 {
            assert!(round < 399, "the run did not end, killed at {checkpoint}");
            let worked = if killed {
                api.worker().run_one().await.unwrap()
            } else {
                match doomed.run_one().await {
                    Ok(worked) => worked,
                    Err(Stop::Killed) => {
                        killed = true;
                        api.wait_for_rollback().await;
                        true
                    }
                    Err(Stop::Database(err)) => panic!("{err}"),
                }
            };
            if !worked && !approve_all(&api, &id).await {
                break;
            }
        }
        let run = api.run(&id).await;
        assert_eq!(
            run["run"]["status"], "succeeded",
            "killed at checkpoint {checkpoint}"
        );
        assert_eq!(
            step(&run, "end")["output"],
            expected(),
            "killed at checkpoint {checkpoint}"
        );
        if checkpoint != i64::MAX {
            if !killed {
                break;
            }
            kills += 1;
        }
    }
    // 17 steps run, with four checkpoints each. Five times, ended items are noticed.
    assert_eq!(kills, 17 * 4 + 5 * 2);
    // No step was completed twice, and each item exists once.
    let twice = "SELECT count(*)::text FROM (SELECT FROM step_attempt WHERE outcome = 'completed'
                 GROUP BY execution_id, node_id HAVING count(*) > 1) x";
    assert_eq!(api.client.text(twice).await, "0");
    let each = "SELECT string_agg(DISTINCT items::text, ',') FROM (
                SELECT count(*) AS items FROM execution WHERE root_id IS NOT NULL GROUP BY root_id) x";
    assert_eq!(api.client.text(each).await, "6");
}

#[sqlx::test]
async fn many_workers_share_a_nested_loop(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = nested(&api).await;
    let mut runs = vec![];
    for _ in 0..8 {
        runs.push(api.start(&workflow).await);
    }
    for _ in 0..4 {
        futures::future::join_all((0..6).map(|_| api.drain())).await;
        for id in &runs {
            approve_all(&api, id).await;
        }
    }
    api.drain().await;
    for id in &runs {
        let run = api.run(id).await;
        assert_eq!(
            (&run["run"]["status"], &step(&run, "end")["output"]),
            (&json!("succeeded"), &expected())
        );
    }
}

#[sqlx::test]
async fn stopping_a_run_stops_everything_below_it(db: PgPool) {
    let api = Api::new(db).await;
    let workflow = api
        .workflow(
            json!([
                ["start", "manual", { "input": [[1, 2], [3]] }],
                ["a", "loop", { "items": "{{ input }}", "parallel": 2 }],
                ["b", "loop", { "items": "{{ input }}", "parallel": 2 }],
                ["pause", "delay", { "seconds": 3600 }],
            ]),
            json!([["start", "main", "a"], ["a", "each", "b"], ["b", "each", "pause"]]),
        )
        .await;
    let id = api.start(&workflow).await;
    api.drain().await;
    let count = "SELECT count(*)::text FROM execution WHERE status = 'running'";
    assert_eq!(api.client.text(count).await, "6");
    api.ok("POST", &format!("/api/runs/{id}/stop"), Value::Null).await;
    assert_eq!(api.client.text(count).await, "0");
    let open = "SELECT count(*)::text FROM step WHERE status IN ('queued', 'running', 'waiting')";
    assert_eq!(api.client.text(open).await, "0");
    api.drain().await;
    assert_eq!(api.run(&id).await["run"]["status"], "cancelled");

    // Stopping one item is a failure of the loop.
    let id = api.start(&workflow).await;
    api.drain().await;
    let (first, _) = item(&api.run(&id).await, 0);
    api.ok("POST", &format!("/api/runs/{first}/stop"), Value::Null)
        .await;
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "failed");
    assert_eq!(step(&run, "a")["error"], "Item 1 of 2: It was stopped.");
    assert_eq!(api.client.text(count).await, "0");

    api.ok("DELETE", &format!("/api/workflows/{workflow}"), Value::Null)
        .await;
    assert_eq!(api.client.text("SELECT count(*)::text FROM execution").await, "0");
}

#[sqlx::test]
async fn results_that_are_too_large_fail_the_loop(db: PgPool) {
    let api = Api::new(db).await;
    let large = json!(["one", "set", { "fields": [{ "name": "v", "value": "x".repeat(400_000) }] }]);
    let workflow = simple(&api, json!([1, 2, 3]), large, json!({}), json!({})).await;
    let id = api.start(&workflow).await;
    api.drain().await;
    let run = api.run(&id).await;
    assert_eq!(run["run"]["status"], "failed");
    assert!(step(&run, "all")["error"].as_str().unwrap().contains("1 MB"));
}

/// Stopping and deleting lock runs from the outside to the inside, while workers start new items. A wrong
/// order of locks would be a deadlock, which the database ends with an error.
#[sqlx::test]
async fn stopping_and_deleting_never_block_the_workers(db: PgPool) {
    let api = Api::new(db).await;
    for round in 0..12 {
        let workflow = api
            .workflow(
                json!([
                    ["start", "manual", { "input": [(0..15).collect::<Vec<_>>(), (0..15).collect::<Vec<_>>()] }],
                    ["a", "loop", { "items": "{{ input }}", "parallel": 2 }],
                    ["b", "loop", { "items": "{{ input }}", "parallel": 3 }],
                    ["c", "join", {}],
                ]),
                json!([["start", "main", "a"], ["a", "each", "b"], ["b", "each", "c"]]),
            )
            .await;
        let mut runs = vec![];
        for _ in 0..3 {
            runs.push(api.start(&workflow).await);
        }
        let stop = async {
            tokio::time::sleep(std::time::Duration::from_millis(30 + 15 * round)).await;
            for id in &runs[..2] {
                let (status, answer) = api
                    .call("POST", &format!("/api/runs/{id}/stop"), Value::Null)
                    .await;
                assert!(
                    status == StatusCode::OK || status == StatusCode::CONFLICT,
                    "{answer}"
                );
            }
            if round % 2 == 0 {
                api.ok("DELETE", &format!("/api/workflows/{workflow}"), Value::Null)
                    .await;
            }
        };
        futures::join!(stop, futures::future::join_all((0..5).map(|_| api.drain())));
        api.drain().await;
        let open = "SELECT count(*)::text FROM execution WHERE status = 'running'";
        assert_eq!(api.client.text(open).await, "0");
    }
}
