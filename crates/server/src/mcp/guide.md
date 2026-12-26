# How to build a Squidfeet workflow

A workflow is a graph of steps without circles. It has exactly one start step. Data flows along the connections as JSON.

```json
{
  "nodes": [
    { "id": "start", "name": "Every morning", "type": "schedule", "config": { "cron": "0 9 * * 1-5", "timezone": "Asia/Singapore" } },
    { "id": "fetch", "name": "Fetch jobs", "type": "http", "config": { "method": "GET", "url": "https://example.com/jobs.json" },
      "policy": { "attempts": 3, "waitSeconds": 10, "timeoutSeconds": 30, "onError": "continue" } },
    { "id": "any", "name": "Any jobs?", "type": "condition", "config": { "test": "input.body.jobs | length > 0" } },
    { "id": "report", "name": "Report", "type": "set", "config": { "fields": [
      { "name": "count", "value": "{{ input.body.jobs | length }}" },
      { "name": "first", "value": "{{ steps.fetch.body.jobs[0].title }}" } ] } },
    { "id": "problem", "name": "Problem", "type": "set", "config": { "fields": [ { "name": "message", "value": "{{ input.error }}" } ] } }
  ],
  "edges": [
    { "from": "start", "output": "main", "to": "fetch" },
    { "from": "fetch", "output": "main", "to": "any" },
    { "from": "any", "output": "true", "to": "report" },
    { "from": "fetch", "output": "error", "to": "problem" }
  ]
}
```

## Steps

`id` starts with a letter and uses a-z, 0-9 and _. `position` is optional: steps without one are placed automatically. Keep the positions of steps that already have one.

| type | config | Gives | Outputs |
|---|---|---|---|
| `manual` (start) | `{"input": {…}}` | The input, or the `input` passed to `run_workflow` | `main` |
| `schedule` (start) | `{"cron": "0 9 * * *", "timezone": "Asia/Singapore"}`, five fields, at most once a minute | `{"scheduledAt": …}` | `main` |
| `webhook` (start) | `{"sample": {"body": {}, "query": {}, "headers": {}}}`, used for test runs | `{"body", "query", "headers"}` of the request | `main` |
| `http` | `{"method": "GET", "url": "…", "headers": [{"name": "…", "value": "…"}], "body": "text, usually JSON", "repeatable": false, "credential": "ID, optional"}` | `{"status", "headers", "body"}`, with a JSON body already parsed. A status of 400 or more is a failure | `main` |
| `mcp` | `{"url": "https://…/mcp", "tool": "…", "arguments": {…}, "repeatable": false, "credential": "ID, optional"}`: calls one tool of another MCP server. Get names and arguments from `list_server_tools` | `{"data", "content"}`. `data` is the answer as JSON, or as text. `content` is the unchanged answer | `main` |
| `set` | `{"fields": [{"name": "…", "value": any JSON}]}` | An object with these fields | `main` |
| `condition` | `{"test": "input.salary >= 5000"}`, an expression without braces | Its input | `true`, `false` |
| `loop` | `{"items": "{{ input.jobs }}", "parallel": 1}`: runs the steps after `each` once for every item of the list. At most 1000 items, and at most 20 in `parallel` | On `main`, after all items: `{"count", "results"}`, with what the last step in the loop gave for each item | `each`, `main` |
| `join` | `{}` | An object with the result of each branch that arrived, by step ID | `main` |
| `delay` | `{"seconds": 60}`, up to 30 days | Its input | `main` |
| `approval` | `{"message": "…"}`: the run stops until a person approves or rejects the message and the input | Its input | `approved`, `rejected` |

- Only a `join` can have several incoming connections. Any output can lead to several steps, which then run at the same time.
- Any step except the start can have `"policy": {"onError": "continue"}`. It then also has the output `error`, which gives `{"error", "input", "response"}`. Without it, a failure ends the run.
- The steps after `each` belong to the loop. Connect nothing from outside into them, and continue after the loop from its output `main`. A failing item fails the loop, unless the step that failed has `onError` “continue”. Each item is a run of its own, and `get_run` lists those that need a look.
- `attempts` above 1 is only for `http` and `mcp`.
- `repeatable: true` states that sending a POST or PATCH, or calling a tool, twice does no harm. Otherwise, if its answer is lost, the run stops until a person decides. GET, PUT and DELETE are always repeatable.
- Steps cannot reach private networks, unless the owner allowed the host.
- If a service needs a login, set `credential` to an ID from `list_credentials`. The server adds the secret when it sends the request. A credential works only for its own hosts, and only over https. The owner must allow each workflow to use it: open the workflow, select the step, press “Allow”. Ask them to do that, and to store a missing credential under Credentials.
- Never put a password, token or key into a workflow, and never ask the owner to tell you one. Everybody who can read the workflow or its runs would see it.

## Expressions

Text in `set` values, `http` fields, `mcp` arguments and approval messages can contain MiniJinja expressions (like Jinja2): `{{ input.name }}`.

- `input` is what the previous step gave, `trigger` what the start step gave, and `steps.fetch` what the step `fetch` gave.
- In a loop, `loop.item` is the item, `loop.index` its place from 0, `loop.count` the number of items, and `loop.outer` the loop around it.
- `{{ input.count + 1 }}` alone keeps its type. With other text around it, the result is text.
- In a JSON body, write `{"name": {{ input.name | tojson }}}`. In an address, write `{{ input.query | urlencode }}`.
- A missing name is an error. For an optional value, write `{{ input.note | default("none") }}`.

## Way of working

1. Call `check_workflow` until there are no problems.
2. `create_workflow`, or `get_workflow` and then `update_workflow` with its `revision`.
3. `run_workflow`, then look at each step with `get_run` and `get_step`.
   After a correction, `replay_run` with `from` and `current: true` runs only the corrected step and what follows, with the old results before it.
4. If it should start by itself, call `turn_on_workflow`. Later edits take effect only after you call it again.

Use an `approval` step before anything that a person would want to check, such as sending a message to somebody.
