# Architecture

Status: accepted, 2026-12-23. Only the web and API shell exists so far. See [progress](progress.md).

## 1. Shape of the system

One repository and one PostgreSQL database. The server side is Rust and the web interface is TypeScript with React ([ADR 0011](decisions/0011-rust-server.md)). A few processes are separated by **trust level**, not by feature. This is a modular monolith: module boundaries are enforced in code, and only security boundaries become containers.

```mermaid
flowchart LR
  UI[Web interface] --> API[API server]
  HOOK[Incoming webhooks] --> API
  API --> DB[(PostgreSQL<br/>state, queue, trace, vault)]
  ORC[Orchestrator] <--> DB
  ORC --> BROKER[Action broker<br/>grants, secrets, HTTP]
  BROKER --> DB
  BROKER <--> RUN[Runner<br/>third-party code<br/>no database, no keys]
  BROKER --> EGRESS[Egress proxy]
  EGRESS --> NET[External APIs]
  BROKER --> AI[AI layer<br/>Ollama or cloud]
  UI -. pairs with .-> COMP[Browser companion<br/>on your computer]
```

| Module | Process | Responsibility |
|---|---|---|
| `web` | static files | Interface |
| `api` | API server | Auth, validation, reads, commands, webhooks |
| `engine` | orchestrator | Decides which steps are ready. Pure logic plus a storage interface |
| `broker` | orchestrator host | The only code that decrypts secrets or makes connector HTTP calls |
| `runner` | locked-down container | Code nodes and third-party connector code |
| `connector-sdk` | library | Manifest types, helpers, test kit |
| `vault` | library, broker only | Encryption, grants, rotation |
| `ai` | library | Provider-neutral model calls with recorded inputs |
| `trace` | library | Step, HTTP and AI records, redaction, audit chain |
| `career` | module | First application. Uses only public engine interfaces |

Rule: `engine` must not import `career`. A CI check enforces it, and it keeps the platform generic.

## 2. Workflow definition

A workflow is versioned JSON. Publishing freezes a version, and every execution records the version it runs, so editing never changes a run in progress.

```json
{
  "schemaVersion": 1,
  "nodes": [{ "id": "n1", "type": "http.request", "typeVersion": 1,
    "config": { "method": "GET", "url": "https://api.example.com/jobs" },
    "credential": "cred_ref", "effect": "read",
    "retry": { "max": 3, "backoff": "exponential" }, "timeoutMs": 30000 }],
  "edges": [{ "from": "n1", "output": "success", "to": "n2", "input": "main" }]
}
```

Values may contain expressions that read earlier outputs. The language is MiniJinja. It has no file or network access, and the work of each expression is limited ([ADR 0004](decisions/0004-minijinja-expressions.md)).

The example shows the planned shape with connectors. [engine.md](engine.md) describes the step types that exist now.

Exports never contain secrets, only the names of the credentials needed.

## 3. Execution engine

### State machine

A step instance is identified by `(execution, node)`. Each item of a loop is an execution of its own, below the one with the loop ([ADR 0014](decisions/0014-loops-as-child-runs.md)).

```mermaid
stateDiagram-v2
  [*] --> queued
  queued --> running
  running --> succeeded
  running --> retry_wait
  retry_wait --> queued
  running --> waiting: approval, delay, webhook
  waiting --> queued
  running --> uncertain: crashed during a non-repeatable effect
  uncertain --> queued: person says it did not happen
  uncertain --> succeeded: person says it did
  running --> failed
  queued --> skipped: every incoming edge is dead
  queued --> cancelled
```

### The central invariant

> Saving a step's result, computing which steps are now ready, and enqueueing them happen in **one database transaction**.

After a crash the database therefore shows either "not finished" or "finished, and successors queued", never something between. Experiment A tested this mechanism.

### Joins

An edge becomes *live* when its source chose that output, or *dead* when it did not or was skipped. A node is ready when none of its incoming edges is undecided and at least one is live. If all are dead, it is skipped and its outgoing edges become dead. Skips therefore propagate, and a join cannot wait for a branch that was never taken. Loops are explicit container nodes, so the graph itself stays acyclic, and validation rejects cycles.

Concurrent completions of two branches lock the execution row before evaluating the join, so exactly one of them releases it.

### Side effects

Exactly-once external effects are impossible to guarantee with retries, because the acknowledgement itself can be lost. Every action declares an effect class:

| Class | Example | After a crash or timeout |
|---|---|---|
| `read` | GET a job list | Retry automatically |
| `idempotent` | POST with an idempotency key | Retry with the same key |
| `non_repeatable` | Send an email, submit a form | Go to `uncertain`, ask a person |

Actions with no declared class are treated as `non_repeatable`.

### Other behaviour

- **Queue:** the step rows themselves, claimed with `FOR UPDATE SKIP LOCKED`. There is no separate job table that could disagree with them. An attempt number and a lease protect each claim. A worker returns steps with an expired lease to the queue.
- **Cancellation:** a flag checked between steps, plus an abort signal for running calls.
- **Replay:** a new execution can start from any step, reusing recorded earlier outputs. Non-repeatable steps need confirmation again.
- **Approvals:** a `waiting` step tied to a **hash of the exact content** shown. If the content changes, the approval is void.

## 4. Connectors

| Tier | Written as | Runs where | Trust |
|---|---|---|---|
| 1. Declarative | JSON manifest, often imported from OpenAPI | Broker. No custom code | Highest |
| 2. SDK | TypeScript package, or a WebAssembly module if Phase 4 shows it works well | Runner | Untrusted |
| 3. Adapted | Selected Activepieces pieces, built from source | Runner, through an adapter | Untrusted |

A manifest declares identity, version, licence, auth schemes, allowed hosts, actions, triggers, JSON Schemas for input and output, pagination, rate limits, error mapping and effect classes.

**Secrets stay out of connector code.** A runner asks the broker to make a request, naming the credential by reference. The broker checks the grant and the allowed hosts, adds the secret, sends the request, redacts, and records it. Adapted pieces that insist on holding a token are marked in the interface. They receive only that one credential, short-lived where the provider supports it.

That pattern also produces complete HTTP traces, because every call passes through one point.

## 5. Trace and audit

| Record | Contents |
|---|---|
| `execution` | Workflow version, trigger, status, times |
| `step_attempt` | Input, output, error, timing, retry number, credential **name** |
| `http_exchange` | Method, URL, status, headers, body, duration, after redaction |
| `ai_call` | Model, prompt, output, token counts, evidence, decision summary |
| `audit_event` | Who did what: logins, grants, approvals, publishes. Hash-chained |

- Large bodies go to a content-addressed store, with a preview and SHA-256 kept in the row.
- Redaction happens **before** writing: known secret values, their common encodings, and configured fields.
- The audit log is a hash chain: each row includes the hash of the row before it. A chain shows tampering but does not prevent it, so the latest hash is exported with backups.
- An "AI decision explanation" is the model's stated summary plus the evidence it cited. It is **not** proof of how the model reached the answer, and the interface will say so.
- OpenTelemetry export is optional.

## 6. Data model

`user`, `role`, `workflow`, `workflow_version`, `execution`, `step`, `step_attempt`, `edge_state`, `wait`, `http_exchange`, `ai_call`, `blob`, `connector`, `connector_version`, `credential`, `credential_grant`, `webhook`, `schedule`, `audit_event`.

Career tables use a separate schema: `resume_source`, `profile_fact`, `job`, `job_source_ref`, `match`, `document_version`, `application`, `application_event`, `message`.

## 7. AI layer

- Default provider is Ollama. Cloud providers are optional and need a credential grant. The interface shows which data leaves the machine.
- Output must satisfy a JSON Schema, or the step fails.
- Text from job adverts and emails is marked **untrusted**. AI steps produce data only. They cannot choose actions, credentials or recipients, because the graph fixes those before any untrusted text is read. This property is called plan-then-execute.
- Provenance follows the data. An approval screen lists every untrusted source that influenced the content, so untrusted text cannot pass as the platform's own words.

## 8. Career application

**Profile.** Text extraction is deterministic. A model may propose structure, but each `profile_fact` must carry the source quote and its position, and code checks that the quote exists in the resume. Facts are `verified` (quoted from the resume), `confirmed` (by you) or `inferred` (by AI). Only the first two may appear in documents.

**Scoring.** The score is computed by code, not by a model:

`score = 100 × Σ(wᵢ × sᵢ) / Σ wᵢ`, over criteria with known data.

Each `sᵢ` is between 0 and 1 and links to its evidence in the resume and the advert. Weights are yours to edit. Unknown criteria are left out of the sum and reported as **coverage**, so "80, based on 5 of 9 criteria" is distinguishable from a full 80. Hard constraints, such as work eligibility, are shown separately and never averaged away. The score is a preference ranking, not a probability of getting the job.

**Singapore eligibility.** Rules are dated data, not code. For example, the [Employment Pass minimum](https://www.mom.gov.sg/passes-and-permits/employment-pass/eligibility) rises from S$5,600 to S$6,000 for new applications from 1 January 2027 (non-financial sectors, youngest applicants). The app only raises a concern and links to MOM.

**Tailoring.** The model selects and rephrases facts by ID. Afterwards, code compares every number, date, employer, title and skill with the fact list, and anything unmatched blocks the document until you resolve it. This catches invented entities, but not every exaggeration, so the comparison view and your approval remain necessary.

**Submission.** A visible Playwright browser runs on your computer, outside the server. It fills the form, attaches the approved files, takes a screenshot and stops. See research report section 7.

**Email.** Gmail with a Google "Personal" project, or IMAP. Read access comes first. Sending is a separate credential and always needs approval.

## 9. Deployment

Docker Compose with `web/api`, `orchestrator`, `runner`, `egress` and `postgres`. Only the web port is published, on `127.0.0.1` by default. The default port is 8600. Triggers from the public internet need a tunnel or a server. Polling works without one.

## 10. Known weaknesses of this design

1. Higher latency per step than an in-memory engine. To be measured in Phase 2.
2. Full traces hold personal data and grow. Retention limits and per-node "do not store body" are required, not optional.
3. Containers share the host kernel. A runner escape is unlikely, not impossible.
4. The Activepieces adapter follows an interface we do not control, so it is optional and version-pinned.
5. The browser companion adds an install step on your computer.
