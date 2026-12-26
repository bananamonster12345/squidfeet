# How the engine runs a workflow

The rules are in `crates/engine`, which has no database and no network. `crates/server/src/worker.rs` stores the results and claims the work.

## A run
1. A run always uses a frozen version of the workflow. **Run** freezes the saved draft, unless the last version is the same. Later edits do not change the run.
2. The start step is queued. Sixteen workers in the server take queued steps, oldest first.
3. When a step ends, one database transaction saves its result, decides which steps follow, and queues them.
4. The run is **done** when no step is open. It **fails** when a step fails. Steps that are still open are then cancelled.

Independent branches run at the same time.

You can stop a run at any time. Open steps are then cancelled. A request that is already on its way cannot be called back, but its answer is ignored.

## Starting without you
A workflow with a Schedule or Webhook start step has a switch. **Turn on** freezes the saved draft and makes it the active version. Later edits have no effect until you press **Update active version**.

- **Schedule:** the run and the next due time are saved in one transaction, so a crash can neither lose a run nor start it twice. If the server was off, it makes up for missed times with one run. Times follow the time zone you choose, including clock changes: a time that is skipped runs right after the change, and a time that occurs twice runs once.
- **Webhook:** another service sends a POST request to a secret address. The address is shown once, and only its hash is stored. The server answers `202` as soon as the run is saved. If a service sends the same event twice, two runs start.
- At most 100 runs of one workflow can be open. Beyond that, webhooks get `429` and scheduled runs are left out, with a warning in the server log.

Finished runs are deleted after 90 days. `KEEP_RUNS_DAYS` changes that.

## Which step runs next
A connection is *live* if its source step ended on that output, and *dead* if the source ended on another output or did not run. A step runs when all of its incoming connections are decided and at least one is live. If all are dead, the step is marked **not taken**, and its own connections become dead. A Join therefore never waits for a branch that was not taken.

## After a crash
- A worker holds a step for at most 30 seconds, its *lease*. If the server stops, the step continues after the lease ends, so recovery can take up to 30 seconds.
- A step with a saved result never runs again. A step that was cut off before its result was saved runs again from the beginning. For steps that only calculate, this has no outside effect. HTTP steps follow the rules below.
- Each claim has an attempt number, and only the latest attempt can save. A worker that was slow instead of dead cannot overwrite a newer result.
- A step that is interrupted five times fails, because it probably causes the crashes.
- Delays and approvals are rows in the database. Waiting uses no memory and survives a restart.

## Requests that must not be sent twice
No program can guarantee that a request takes effect exactly once, because the answer itself can be lost. Squidfeet therefore distinguishes two kinds ([ADR 0003](decisions/0003-effect-classes.md)).

| Request | When the answer is lost |
|---|---|
| GET, HEAD, PUT, DELETE. HTTP defines that repeating them changes nothing | Sent again |
| POST or PATCH marked “sending this twice does no harm” | Sent again, with the same `Idempotency-Key` header |
| Any other POST or PATCH | The step becomes **unclear** and asks you: did it arrive, or shall it be sent again? |

Attempts follow the same rule. Any request is repeated if it was never sent, or if the server turned it away with 429 or 503. After another server error, only the first two kinds are. Answers such as 404 are not repeated, because they would not change. The pause doubles each time, up to an hour, and a longer `Retry-After` of the service is respected.

## Where HTTP steps can connect
Only to public addresses. Your router, other devices, cloud metadata and the server itself are refused (SSRF). The check happens when connecting, after the name was looked up, so a name that changes its address in between does not get through. To allow a device, name it in `ALLOWED_PRIVATE_HOSTS`, for example `homeassistant.local,192.168.1.20`.

Redirects are followed for GET and HEAD, on the same host only, so that your headers do not reach another one.

## Tools of other MCP servers
The step **MCP tool** uses one tool of another MCP server. Enter its address, press **Connect and show tools**, choose a tool and fill in its arguments. The output has `data`, the answer as JSON or text, and `content`, the unchanged answer.

- A tool can do anything on the other side, so a lost answer makes the step unclear, unless you state that calling it twice does no harm.
- The rules for addresses and credentials are the same as for HTTP steps.
- The server must be reachable over Streamable HTTP, in a revision from 2025-03-26 to 2026-07-28. Servers that are started as a local program (stdio), OAuth, and tools that ask a question in between are not supported yet. See [ADR 0013](decisions/0013-mcp-client.md).

## Logins for other services
Store a key or password under **Credentials**, choose it in the step, and allow the workflow to use it. Four kinds exist: a bearer token, a key in a header, a key in the address, and a user name with password. OAuth2 is not there yet.

What protects the secret:
- **At rest** it is encrypted with AES-256-GCM. The master key is outside the database and its backups ([ADR 0006](decisions/0006-credential-encryption.md)).
- **In use** it goes only to the hosts that you named, only over HTTPS, and only from workflows that you allowed. Private hosts in `ALLOWED_PRIVATE_HOSTS` may use plain HTTP. Redirects are not followed.
- **In runs** you see the request and the name of the credential. If the service repeats the secret in its answer, it is replaced with `[hidden]` before anything is saved. This finds the usual encodings: percent, JSON, Base64 and hexadecimal. It cannot find a secret that the service changed in another way, for example reversed or split.

A key that you type into the address, headers or body is an ordinary value, and runs show it. The permission covers the whole workflow: every HTTP and MCP step in it can use the credential, also steps that are added later.

## Limits
| What | Limit |
|---|---|
| Steps in a workflow | 200 |
| Data of one step | 1 MB |
| Work for one expression | 200,000 units, about a millisecond |
| Delay | 1 second to 30 days |
| Attempts of an HTTP or MCP step | 1 to 10 |
| Time limit of a request, or of an MCP step as a whole | 1 second to 5 minutes |
| Shortest schedule | Every minute |
| Circles | Refused |

# Steps

| Step | Does | Continues on |
|---|---|---|
| Start by hand | Begins the run with the JSON you enter | the next step |
| Schedule | Gives `scheduledAt`, the time that was due | the next step |
| Webhook | Gives `body`, `query` and `headers` of the request, without logins and cookies | the next step |
| HTTP request | Gives `status`, `headers` and `body` of the answer. JSON is ready to use | the next step |
| Set data | Builds an object from the listed fields | the next step |
| Condition | Passes its input on unchanged | `true` or `false` |
| Join | Waits for all live branches. Gives an object with one entry for each of them, named by step ID | the next step |
| Delay | Passes its input on after the time you set | the next step |
| Approval | Shows a message and its input, then waits for you | `approved` or `rejected` |

Every step except the start can have an extra `error` output. If the step fails, the run continues there with `error`, `input` and `response`, instead of ending.

Only a Join can have several incoming connections.

## Expressions
Expressions use the [MiniJinja](https://docs.rs/minijinja/latest/minijinja/syntax/index.html) language, see [ADR 0004](decisions/0004-minijinja-expressions.md).

| Name | Contains |
|---|---|
| `input` | What the previous step passed on |
| `trigger` | The data of the Start step |
| `steps.set_1` | The output of a step, by its ID. Only steps that ran exist |

- `{{ input.salary * 12 }}` alone in a field gives a number. `Pays {{ input.salary }}` gives text.
- `{{ input.jobs | selectattr("city", "eq", "SG") | list }}` filters a list.
- `{"name": {{ input.name | tojson }}}` puts text safely into JSON. `{{ input.query | urlencode }}` does the same for an address.
- A Condition takes the expression without brackets: `input.salary >= 5000 and "Rust" in input.skills`.
- A missing name is an error, never an empty value. For an optional value, write `input.note | default("none")`.

## Approvals
The page shows a message and the data that continues, with a hash of both. Your answer names that hash. If the stored content no longer matches it, the server refuses the answer. The activity log records who decided, what, and the hash.
