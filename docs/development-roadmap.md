# Development roadmap

Status: accepted, 2026-12-23. Each phase ends deployable and adds a vertical slice: database, API, interface, tests, documentation.

**Definition of done for every phase:** acceptance criteria demonstrated on a clean `docker compose up`, tests green in CI, documents and `progress.md` updated, no control in the interface that does nothing. A page appears in the navigation only when it works.

## Order since 2026-12-26

The goal is a platform that runs automations by itself and speaks MCP. The steps below come first, and the phases further down keep describing their content and tests.

1. Schedules, webhooks, HTTP step, retries, timeouts, error path, stopping a run.
2. MCP server: AI apps can list, build, run and inspect workflows.
3. Encrypted credentials for HTTP steps, with redaction. OAuth2 stays in Phase 3.
4. MCP client step: workflows use the tools of other MCP servers.
5. Loops, replay, import and export.

All five are built and in review.

Then the remaining parts of Phases 3 and 4, and the career application.

## Changes to the original order

1. **Credential encryption, SSRF checks and redaction move from Phase 4 to Phase 3.** The first real API call needs them, and secrets written to traces cannot reliably be removed later.
2. **Per-step tracing moves into Phase 2.** Engine state and trace are the same rows. Phase 4 then adds search, timeline, audit and isolation.
3. **Approval nodes arrive in Phase 2**, because later phases depend on them.
4. **Third-party connector code waits for Phase 4**, when the isolated runner exists. Phase 3 connectors are declarative only.

## Phase 0. Research and architecture
Complete. The build decision was approved on 2026-12-23.

## Phase 1. Foundation
- **Objective:** a secure, empty shell you can run and back up.
- **Architecture change:** monorepo, API, web, PostgreSQL, migrations.
- **Tasks:** repository and CI; licence gate; first-run owner setup; sessions with Argon2id; design system and shell; settings; health page with real checks; backup and restore commands.
- **Depends on:** Phase 0.
- **Accept when:** a clean clone starts with one command; a wrong password is rate limited; a backup restores into an empty database; CI blocks a test GPL dependency.
- **Tests:** auth, migrations up from empty, Host and Origin checks, interface smoke test.
- **Docs:** README, setup, backup.
- **Security:** T11, T13. Binds to localhost by default.

## Phase 2. Workflow engine
Built in two parts. Part 1 draws and runs: canvas, manual start, set data, condition, join, delay, approval, run view. Part 2 adds control: schedule, loop, error handler, retries, timeouts, cancellation, replay, import and export.

- **Objective:** draw, run, crash and resume a workflow.
- **Architecture change:** `engine`, orchestrator, queue, step tables.
- **Tasks:** definition schema and versions; canvas; nodes for manual trigger, schedule, set data, condition, loop, parallel and join, delay, approval, error handler; retries, timeouts, cancellation; replay from a step; import and export; first Execution Inspector.
- **Depends on:** Phase 1.
- **Accept when:** a kill at every transition of a test workflow gives the correct final state; completed steps never rerun; a paused approval survives a restart; two branches overlap in time.
- **Tests:** property-based tests on random graphs compared with a simple reference scheduler; fault injection; expression attacks; measured step latency.
- **Docs:** engine semantics, node reference.
- **Security:** T3, T5, T6, T15.

## Phase 3. Integration system
- **Objective:** connect to almost any REST API without writing code.
- **Architecture change:** `broker`, `vault`, `connector-sdk`, egress proxy.
- **Tasks:** HTTP node with pagination, rate limits and response mapping; API key, bearer, basic and OAuth2; Credential Vault with grants; API Explorer; OpenAPI import; webhooks in and out; manifest format; install, update, disable and remove.
- **Depends on:** Phase 2.
- **Accept when:** an OpenAPI file for a real service becomes a working connector; OAuth2 refresh works against a local test provider **and** one real provider; canary secrets appear nowhere in the database or logs.
- **Tests:** mock server for paging, 429 and timeouts; the SSRF table; vault tamper tests.
- **Docs:** `integrations.md`, `api.md`.
- **Security:** T1 in part, T2, T7 to T10.

## Phase 4. Observability and security
- **Objective:** debugging and control at SIEM quality.
- **Architecture change:** isolated `runner`, audit chain.
- **Tasks:** timeline, search, failure view, run comparison; audit page; roles; retention; runner container; code node; connector SDK; Activepieces adapter with a few pieces, in a Node.js runner.
- **Depends on:** Phase 3.
- **Accept when:** a hostile test connector fails every attempt in T1; an edited audit row is detected; a failed run can be found by error text.
- **Tests:** hostile connector suite, permission matrix, retention.
- **Docs:** `security.md`, connector guide.
- **Security:** T1, T9, T14.

## Phase 5. Career foundation
- **Objective:** a resume in, a corrected profile and real jobs out.
- **Architecture change:** `career` module and schema.
- **Tasks:** PDF, DOCX and TXT upload; evidence-linked facts; correction screen; Greenhouse, Lever, Ashby and Careers@Gov sources; Adzuna with your key; manual job entry; duplicate detection; Job Discovery page.
- **Depends on:** Phase 4, for parsing in the runner. Live checks need network access to the job boards.
- **Accept when:** every extracted fact shows its source quote; each enabled source has returned live data; duplicates across two sources merge and can be split.
- **Tests:** a set of synthetic resumes with known answers, reporting precision and recall per field; recorded responses for each source.
- **Docs:** source terms register, reviewed per source.
- **Security:** T12. Personal data retention and deletion.

## Phase 6. AI intelligence
- **Objective:** explainable matches and truthful documents.
- **Architecture change:** `ai` module.
- **Tasks:** requirement extraction with quotes; scoring with editable weights; tailored resume and cover letter; fact check; versions and comparison; DOCX and PDF output.
- **Depends on:** Phase 5. Ollama or a cloud key.
- **Accept when:** the same inputs and weights give the same score; seeded fabrications in test drafts are blocked; every score links to evidence.
- **Tests:** labelled job and resume pairs; fabrication test set with the miss rate reported; injection corpus.
- **Docs:** scoring method, model comparison and limits.
- **Security:** T4, T15.

## Phase 7. Application pipeline
- **Objective:** approve, submit, track and follow up.
- **Architecture change:** browser companion, mail connector.
- **Tasks:** application states and tracker; approval screen; form preparation; confirmation record; Gmail or IMAP reading; message matching and classification; interview dates; follow-up drafts; dashboard.
- **Depends on:** Phase 6. A mail credential from you.
- **Accept when:** nothing is sent without approval under fault injection; a CAPTCHA hands over to you; form filling works on a local copy of each supported form before any real one.
- **Tests:** kill around submission; altered content after approval; synthetic mailbox with a confusion matrix.
- **Docs:** supported sites and their limits.
- **Security:** T4 to T6.

## Phase 8. Release
- **Objective:** someone else can install and trust it.
- **Tasks:** full end-to-end suite, upgrade tests, threat-model review, accessibility check, contributor guide, notices, templates, release build.
- **Accept when:** a person who has not seen the project installs it from the README and runs a template.
- **Security:** every row of the threat model has a passing test or a written exception.

## Main risks

| Risk | Sign | Response |
|---|---|---|
| Scope is very large | A phase stops being demonstrable | Cut features inside the phase, never the tests |
| Engine bugs in rare orderings | Property tests find divergence | Stop feature work until fixed |
| Source terms change | Blocked calls | Sources are separate connectors that can be disabled |
| Local models too weak for tailoring | High block rate in Phase 6 | Offer a cloud model, with the data flow shown |
