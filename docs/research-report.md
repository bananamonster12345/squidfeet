# Phase 0 research report

Date: 2026-12-23. Status: complete, accepted.
Companions: [licence report](licence-report.md), [architecture](architecture.md), [threat model](threat-model.md), [roadmap](development-roadmap.md).

## 1. Answer first

**Build the engine, the trace store, the credential boundary and the generic API connector ourselves. Reuse libraries for everything underneath, and reuse Activepieces connectors and career-ops job-source adapters as MIT source. Fork nothing.**

Four findings drive this.

1. **None of the engines inspected gives us the whole requirement.** The brief needs permissive licensing, a graph with real parallel branches, durable state after every node, and a complete trace. Each candidate misses at least one (section 3).
2. **Generic API reach does not need a catalogue.** One HTTP executor plus OpenAPI import covers most services. The 751 Activepieces community connector folders are a bonus on top, and we confirmed that one runs outside Activepieces (experiment B).
3. **Candidates cannot submit applications through the ATS APIs.** The Greenhouse and Lever submission endpoints need a key issued by the *employer*. Submission must therefore be assisted form filling, never an API integration.
4. **The most important Singapore source is legally awkward.** MyCareersFuture's terms forbid storing its content in a retrieval system or caching it without written permission, although a public endpoint exists. It is excluded by default (section 7).

## 2. Method and limits

- 55 repositories were downloaded and pinned to a commit (appendix A). Claims about code come from reading those files, and the paths are given.
- Commit counts are for the default branch since 2026-06-23. Stars and issue counts come from GitHub search on 2026-12-23. Stars are not used as a quality measure.
- Labels: **[code]** read in source, **[doc]** from the project's or vendor's own document, **[test]** measured here, **[judgement]** my inference.
- Depth varied. Activepieces' engine was read most closely. For the others, I read the files that decide persistence, isolation, secrets and licensing, not the whole codebase. Kestra's and Temporal's executors were read at structure level.
- Not done: no engine was installed and benchmarked, no pull-request histories were read, and issues were sampled by reaction count and keyword. No live ATS endpoint was called, because this environment's network blocks them. Those calls are the first acceptance test of Phase 5.

## 3. Workflow engines

### 3.1 Comparison matrix

| Project | Licence boundary | Stack | Commits, 6 mo | Execution model | State durability | Least self-host footprint |
|---|---|---|---|---|---|---|
| [Activepieces](https://github.com/activepieces/activepieces) 0.95.0 | MIT, except `packages/ee` and `server/api/src/app/ee` | TypeScript | 2,644 | Linked list of steps walked in one process | Snapshot every 15 s | App, worker, Postgres, Redis |
| [Windmill](https://github.com/windmill-labs/windmill) 1.918 | AGPLv3, plus proprietary enterprise code. Clients and OpenFlow spec Apache-2.0 | Rust, Svelte | 2,982 | Each step is its own queued job | Per step, in Postgres | Server, workers, Postgres |
| [Node-RED](https://github.com/node-red/node-red) 5.0.12 | Apache-2.0 | JavaScript | 353 | In-memory message passing | None for messages in flight | One process |
| [Kestra](https://github.com/kestra-io/kestra) 2.1.2 | Apache-2.0. Enterprise edition is separate | Java, Vue | 3,614 | YAML tasks, executor and workers over a queue | Per task, in a database | Kestra, Postgres |
| [Huginn](https://github.com/huginn/huginn) | MIT | Ruby on Rails | 335 | Agents pass events through delayed_job | Events are rows | Rails, a database |
| [Temporal](https://github.com/temporalio/temporal) 1.33 | MIT | Go, many SDKs | 1,260 | Workflow code replayed from event history | Every event | Server cluster, database, workers |
| [n8n](https://github.com/n8n-io/n8n) 3.8.0 | Sustainable Use License, plus enterprise files. **Not open source** | TypeScript, Vue | 9,264 | Execution stack walked in memory | Saving progress per node is **off** by default | n8n, a database |
| [Trigger.dev](https://github.com/triggerdotdev/trigger.dev) 4.9 | Apache-2.0, SDK packages MIT | TypeScript | 2,216 | Code-first tasks | Yes | Postgres, Redis, ClickHouse, object store, registry, supervisor |
| [Hatchet](https://github.com/hatchet-dev/hatchet) 0.126 | MIT | Go | 1,066 | Code-first DAG tasks | Postgres | Engine, API, Postgres |
| [DBOS Transact](https://github.com/dbos-inc/dbos-transact-ts) 5.9 | MIT core, with hooks for a proprietary package | TypeScript | 158 | Library: function steps checkpointed | Per step, in Postgres | Postgres only |
| [Inngest](https://github.com/inngest/inngest) 1.59 | **SSPL**, Apache-2.0 later | Go | 659 | Code-first steps | Yes | Not assessed |
| [Restate](https://github.com/restatedev/restate) 1.8 | **BSL 1.1** | Rust | 1,031 | Code-first journal | Yes | Not assessed |
| [Automatisch](https://github.com/automatisch/automatisch) 0.15 | AGPLv3, plus `.ee.` files | JavaScript | 0 | Linear flows | Not assessed | Postgres, Redis |
| [Sim](https://github.com/simstudioai/sim) | Apache-2.0, except `apps/sim/ee` | TypeScript | 5,599 | AI-agent canvas | Not assessed | Not assessed |
| [Dify](https://github.com/langgenius/dify) 1.21 | Modified Apache: no multi-tenant service, logo must stay | Python, TypeScript | 5,304 | AI-app canvas | Not assessed | Many services |
| [Flowise](https://github.com/FlowiseAI/Flowise) | Apache-2.0, plus commercial parts. **Archived** | TypeScript | 31 | AI-app canvas | Not assessed | Not assessed |
| [ByteChef](https://github.com/bytechefhq/bytechef) | Apache-2.0, except `ee` folders | Java, React | Not counted | Visual flows on the Atlas engine | Not assessed | Not assessed |

### 3.2 Integrations, credentials and observability

| Project | Integration model | Credential handling | Trace and logs | Main limitation for us |
|---|---|---|---|---|
| Activepieces | npm "pieces" with typed props, auth, actions and triggers [code] | AES-256-CBC, one instance key [code: `api/src/app/helper/encryption.ts`] | Step inputs and outputs in one compressed log per run | No parallel branches: [issue 1204](https://github.com/activepieces/activepieces/issues/1204) has been open since 2023. RBAC and audit logs are enterprise code |
| Windmill | Scripts in many languages, typed resources | Per-workspace key. Instance settings are stored in plain text [doc: `backend/THREAT_MODEL.md`] | Per job | AGPL. nsjail is off by default, so default isolation is only a PID namespace [doc, same file] |
| Node-RED | npm nodes that run inside the runtime | AES-256-CTR file, no authentication tag [code: `runtime/lib/nodes/credentials.js`] | Debug sidebar, no execution history | A crash loses messages in flight. Function nodes use Node's `vm`, which Node documents as not a security boundary |
| Kestra | Java plugins | Open-source edition reads `SECRET_*` environment variables, base64 only [code: `SecretService.java`] | Strong: per-task state, logs, metrics | No secret store in open source ([issue 24026](https://github.com/kestra-io/kestra/issues/24026)). RBAC is enterprise. Java connectors |
| Huginn | Ruby agent classes | **Plain text** column [code: `user_credential.rb`; [issue 1843](https://github.com/huginn/huginn/issues/1843), open since 2016] | Agent logs | No execution as a unit, so no per-run trace |
| Temporal | None. You write activities | None for third-party services | Complete event history | Workflows are deterministic code, so a visual graph needs an interpreter on top, and the whole cluster must be operated |
| n8n | 555 `*.node.ts` files in `nodes-base` | AES-256-CBC and newer AES-256-GCM paths [code: `core/src/encryption`] | Good per-node view | Licence. SSRF protection is **off** by default [code: `ssrf-protection.config.ts`]. Expression sandbox escapes such as [CVE-2026-25049](https://thehackernews.com/2026/02/critical-n8n-flaw-cve-2026-25049.html?hl=en), CVSS 9.4 |

### 3.3 What the source shows about execution

**Activepieces.** `flow-executor.ts` is a `while` loop over `nextAction`. `loop-executor.ts` awaits each iteration in turn. `flow-run-progress-reporter.ts` flushes live runs every 15,000 ms (`SNAPSHOT_FLUSH_INTERVAL_MS`). If a worker dies, steps finished since the last flush are absent from the saved state, so a retry can run them again. The team's own decision record 000015 describes parallel branches as later work.

**n8n.** Engine v1 keeps `nodeExecutionStack` in memory, and `saveExecutionProgress` defaults to `false`. n8n is writing an engine v2 with an orchestrator, step workers, a step queue and sweepers. Its README says "Do not use it". It is useful evidence: a mature team moved from an in-memory stack to durable, separately queued steps.

**Windmill.** `worker_flow.rs` advances a flow when a step's job completes and records a typed state per module, including `WaitingForEvents` for approvals. This is the closest existing design to ours. It is AGPL, so we take the general idea and no code.

**DBOS.** A step's output is stored in Postgres, and a restarted process skips completed steps. It is a strong library. Two reservations: `src/enterprise.ts` shows features moving into a proprietary package, and it wants the workflow to be a function, while ours is user-edited data that needs its own state tables anyway.

### 3.4 Architecture comparison

| Pattern | Examples | Strength | Weakness | Fit |
|---|---|---|---|---|
| In-process graph walk | Node-RED, n8n v1, Activepieces | Fast and simple | Crash loses recent progress | Poor |
| Event-sourced replay | Temporal, Restate | Strongest guarantees | Determinism rules, heavy operations | Poor for user-drawn graphs |
| Library checkpointing | DBOS | Light | Workflow is code | Medium |
| **State row per step, plus a queue** | Windmill, n8n v2, Kestra | Durable, parallel, and the state *is* the trace | More database writes per step | **Chosen** |

The cost is latency. Every step needs at least one queue pickup and one commit, so this design suits work dominated by network calls, not tight compute loops. Career automation is network-bound.

## 4. Generic API connectivity

| Project | What it offers | Verdict |
|---|---|---|
| [Nango](https://github.com/NangoHQ/nango) | `providers.yaml`: about 1,800 provider auth definitions | Elastic License 2.0. **Do not copy the file.** Write our own provider presets from vendor documents |
| [Pipedream](https://github.com/PipedreamHQ/pipedream) | Very large component library | Its licence excludes "any commercial use". Not usable |
| [Composio](https://github.com/ComposioHQ/composio) | MIT SDK | A client of a hosted service. Conflicts with "no mandatory SaaS" |
| [Activepieces pieces](https://github.com/activepieces/activepieces/tree/main/packages/pieces) | 751 community folders | MIT. **Reuse through an adapter**, built from source |
| [OpenOps blocks](https://github.com/openops-cloud/openops) | Cloud and FinOps blocks, similar layout to Activepieces | Apache-2.0. Later, if useful |
| [Scalar openapi-parser](https://github.com/scalar/scalar) | OpenAPI parsing and validation | MIT. **Use** |
| [readmeio/oas](https://github.com/readmeio/oas), [hey-api](https://github.com/hey-api/openapi-ts) | OpenAPI tooling and code generation | MIT. Alternatives, not needed at first |
| [APIs-guru directory](https://github.com/APIs-guru/openapi-directory) | Collected OpenAPI files | CC0. **Use as an optional import source.** Check each vendor's API terms |
| [Bruno](https://github.com/usebruno/bruno), [Hoppscotch](https://github.com/hoppscotch/hoppscotch) | API clients | MIT. Interface ideas for the API Explorer |

The Activepieces career connectors are for the **employer** side. `greenhouse` calls Harvest and `lever` calls `api.lever.co/v1`, both with employer credentials. `ashby` is a single custom-call action. They do not help a candidate. The `gmail`, `imap`, `microsoft-outlook` and `http` pieces are useful.

## 5. Editor, queue, isolation and vault

| Need | Options read | Decision |
|---|---|---|
| Node canvas | [xyflow](https://github.com/xyflow/xyflow) (MIT, 870 commits), [Rete](https://github.com/retejs/rete) (MIT), [Drawflow](https://github.com/jerosoler/Drawflow) (MIT, last push 2024) | **xyflow.** Dependency files show n8n, Kestra, Activepieces, Windmill, Sim, Automatisch and ByteChef all use it. Keep its small attribution link: the project asks for a subscription if it is removed |
| Queue | [pg-boss](https://github.com/timgit/pg-boss) (MIT), [Graphile Worker](https://github.com/graphile/worker) (MIT), [BullMQ](https://github.com/taskforcesh/bullmq) (MIT, needs Redis) | **pg-boss.** It can enqueue inside our own transaction (experiment A). BullMQ cannot commit atomically with Postgres. pg-boss also sells a Pro dashboard, which we do not need |
| Code isolation | [isolated-vm](https://github.com/laverdet/isolated-vm) (ISC, README says maintenance mode), quickjs-emscripten (MIT), Deno (MIT), containers | **A separate locked-down runner container.** An in-process sandbox is an extra layer, never the boundary |
| Vault | [OpenBao](https://github.com/openbao/openbao) (MPL-2.0), [Infisical](https://github.com/Infisical/infisical) (MIT with many `ee` folders), HashiCorp Vault (not OSI licensed) | **Small built-in envelope encryption** using Node's crypto. OpenBao later, as an optional key provider |

## 6. Career components

| Project | Licence | Finding |
|---|---|---|
| [career-ops](https://github.com/career-ops-hq/career-ops) | MIT | 208 job-source modules in plain JavaScript, with DNS guard, pacing and retry logic. Its rule is to stop before submission. **Best reuse candidate** |
| [freehire](https://github.com/strelov1/freehire) | MIT | Go crawlers for many ATS platforms, about 500 files in `sources`. Good for cross-checking field mappings |
| [job-hunter-sg](https://github.com/haomingkoo/job-hunter-sg) | AGPL-3.0 | The only substantial Singapore project found. It marks LinkedIn and JobStreet "authorization-blocked". Learn from it, copy nothing |
| [job-ops](https://github.com/DaKheera47/job-ops) | AGPL plus **Commons Clause** | Not open source. Do not copy |
| [JobSync](https://github.com/Gsync/jobsync) | MIT | Next.js tracker. Data-model reference |
| [Resume-Matcher](https://github.com/srbhr/Resume-Matcher) | Apache-2.0 | `resume_preservation.py` restores protected fields and flags ungrounded edits **deterministically** after the model writes. **Port the idea, with attribution** |
| [Reactive Resume](https://github.com/reactive-resume/reactive-resume) | MIT | PDF, DOCX and schema packages. Template and renderer reference |
| [OpenResume](https://github.com/xitanggg/open-resume) | AGPL-3.0 | Good PDF line-grouping approach, last commit 2024. Copy nothing |
| [pyresparser](https://github.com/OmkarPathak/pyresparser) | GPL-3.0 | Last push 2023. Reject |
| [Docling](https://github.com/docling-project/docling) | MIT | Strong layout and OCR, but a heavy Python service. Optional, for scanned resumes |
| unpdf, mammoth, docx | MIT, BSD-2, MIT | PDF text, DOCX text, DOCX output. **Use** |
| [JobSpy](https://github.com/speedyapply/JobSpy), [AIHawk](https://github.com/feder-cr/Jobs_Applier_AI_Agent_AIHawk), [Auto_job_applier_linkedIn](https://github.com/GodsScion/Auto_job_applier_linkedIn) | MIT | Scraping or auto-applying on sites whose terms forbid it. **Reject on policy, not licence** |

## 7. Job sources for Singapore

This is a reading of published terms, not legal advice.

| Source | Technical access | Terms | Decision |
|---|---|---|---|
| Greenhouse boards | Public GET, no key [[doc]](https://docs.greenhouse.io/job-board.html) | May be rate limited | **Enable** |
| Lever postings | Published jobs are "publicly viewable" [[doc]](https://github.com/lever/postings-api) | Limit stated for submissions: 2 per second | **Enable** |
| Ashby postings | GET by board name, can include pay [[doc]](https://developers.ashbyhq.com/docs/public-job-posting-api) | The page states no limit | **Enable** |
| SmartRecruiters | Its [Posting API page](https://developers.smartrecruiters.com/docs/posting-api) says a key or OAuth is needed | An open-source adapter uses it without one | **Hold** until clarified |
| Careers@Gov | [OpenGovSG dataset](https://github.com/opengovsg/careersgovsg-jobs-data), 2,194 jobs, updated today | [Personal, non-commercial or internal use](https://jobs.careers.gov.sg/terms-of-use). No republishing | **Enable for personal use**, never in a public hosted service |
| Adzuna | Official API, free key. Another project calls an `sg` endpoint. I did not test it | [Personal job search allowed](https://developer.adzuna.com/docs/terms_of_service). Attribution needed. Display behind a login or full descriptions may need a licence | **Enable with your key**, after checking that a private dashboard counts as personal use |
| MyCareersFuture | Public JSON endpoint, robots.txt reported as allowing all | [Terms](https://www.mycareersfuture.gov.sg/terms-of-use), clauses 11, 15 and 16: caching prohibited, no part "stored in a retrieval system" without written permission | **Off by default.** Request written permission. Until then, you open listings yourself and enter the details manually |
| JobStreet | None for candidates | [Terms](https://sg.jobstreet.com/terms), clauses 7 and 9, bar robots and scraping | **No connector** |
| LinkedIn | Talent APIs are partner products | [User Agreement 8.2](https://oag.ca.gov/sites/default/files/LinkedIn%20California%20Terms%20of%20Service%20Report%20--%20H2%202024.pdf/LinkedIn%20California%20Terms%20of%20Service%20Report%20--%20H2%202024.pdf) bars scraping and bots | **No connector** |
| Indeed | Partner APIs | [Terms](https://www.indeed.com/legal?hl=en) bar automating Indeed Apply | **No connector** |

**A permitted route for the blocked sites [judgement]:** subscribe to their job-alert emails and let the mail connector turn alerts in *your own mailbox* into leads. You then open the listing yourself.

### Submission

- [Greenhouse](https://docs.greenhouse.io/job-board.html): only the submission endpoint needs a key, and it is the employer's board key.
- [Lever](https://github.com/lever/postings-api#apply-to-a-job-posting): the key is generated by a "Super Admin" of the employer's account.
- Result: the platform prepares a form in a visible browser on your computer, checks it, and stops. You approve, and by default you also press the final button. Automatic pressing after approval is allowed per site only where its terms permit it. A CAPTCHA or login always hands control to you.

### Gmail

Reading Gmail uses a restricted scope, and projects in "Testing" status lose authorisation after seven days. Google now documents a **Personal** user type: limited to the account that created it, with no app verification and no seven-day expiry ([source](https://support.google.com/cloud/answer/15549945?hl=en)). That fits a self-hosted tool. It must be chosen when the Google project is first configured. IMAP is the provider-neutral fallback.

## 8. Experiments

Code and output are in [`spikes/`](../spikes/README.md). Versions: Node 22.24, PostgreSQL 16, pg-boss 12.43.

| | Hypothesis | Result |
|---|---|---|
| A | Step state and the next job commit atomically, and a killed worker resumes at the failed step | **Supported.** A rolled-back transaction left 0 jobs. After `SIGKILL` in step b, a second worker finished in 4.2 s. Step a ran once |
| A2 | The external side effect also happens exactly once | **Refuted, as theory predicts.** The effect log was `a,b,b,c` |
| B | Activepieces connectors run outside Activepieces | **Supported for HTTP.** It made a real request with a hand-made context. The Gmail and Greenhouse pieces loaded and exposed their actions, but were not executed |
| C | A guard at DNS-lookup time stops SSRF | **Only partly.** It stopped DNS rebinding, but a literal IP address never reaches the lookup function and got through. A second check on literals closed it |
| D | The proposed dependencies are permissive | **Supported.** 357 installed packages, none restricted to copyleft terms |
| E | JSONata limits runaway expressions by itself | **Refuted.** Four escape attempts returned nothing, but an endless recursion ran until it was killed after 8 s. A time limit is required |

A2 matters most. A worker can die after the remote server acts but before we record it, and no local transaction can cover both machines. "Exactly once" is therefore not something we may promise. The design uses idempotency keys where the API supports them, and an explicit **uncertain** state, resolved by a person, where it does not. A job application must never be sent twice because of a retry.

These are single runs that show a mechanism works. They are not reliability statistics.

## 9. Security concerns found in the field

1. **Expression evaluators are a repeated weak point.** n8n's 2026 CVE bypassed the fix for an earlier one. We will use JSONata, a query language, and never evaluate JavaScript in expressions.
2. **In-process guards are not boundaries.** Activepieces' own comment in `ssrf-guard.ts` says its guard is not one against malicious code. Network limits must be enforced outside the process.
3. **Secure options are often off by default**: n8n's SSRF guard and Windmill's nsjail. Ours must default to on.
4. **CBC and CTR modes do not detect tampering.** Use AES-256-GCM.
5. **Published connector packages lack licence metadata** and bundle third-party code (see the licence report).
6. **Untrusted text reaches AI steps**: job adverts and recruiter emails. Planning before reading limits what injected text can change. A fixed workflow graph gives this property.

## 10. Build versus reuse

| Build ourselves | Why |
|---|---|
| Graph scheduler and step state machine | No permissive engine has durable steps, parallel branches and a visual graph definition in TypeScript |
| Execution trace store and inspector | It is the defining feature, and it is the same data as the engine state |
| HTTP executor, connector manifest and SDK | Secrets, redaction, SSRF checks and tracing all have to happen at this one point |
| Credential vault and grants | Small, and must match our permission model |
| Career module: evidence-linked profile, scoring, application state | No permissive project has verifiable provenance for every claim |
| Approval system | Must be enforced in the engine, not in the interface |

| Reuse | Component |
|---|---|
| Libraries | xyflow, pg-boss, Kysely, Fastify, undici, Ajv, JSONata, openid-client, Scalar parser, ImapFlow, unpdf, mammoth, docx, Playwright, Vercel AI SDK |
| Source, with notices | Selected Activepieces pieces (MIT), selected career-ops providers (MIT), Resume-Matcher's preservation method (Apache-2.0) |
| Data | APIs-guru OpenAPI files (CC0) |
| Ideas only, no code | n8n, Windmill, job-hunter-sg, job-ops, OpenResume |

### Why not fork Activepieces?

It is the strongest alternative: MIT, TypeScript, active, and connector-rich. A fork would give a working product soon. I advise against it because its flow is a linked list and its trace is one compressed file. Those are the two parts you most want to be different, and replacing them touches the engine, the editor and the data model. You would also need to write your own RBAC and audit log, because theirs are enterprise code, while merging from a project that made 2,644 commits in six months. **If speed matters more to you than owning the engine, the fork is the better choice.**

## 11. Recommended stack

> **Changed on 2026-12-23.** The server and engine are now Rust. This section records the original recommendation. See [ADR 0011](decisions/0011-rust-server.md).

| Layer | Choice | Main reason |
|---|---|---|
| Language | TypeScript throughout | One language for engine, SDK and interface, and direct reuse of the MIT sources above |
| API | Fastify | Schema validation built in |
| Data and queue | PostgreSQL with Kysely and pg-boss | One stateful service to back up. Transactional enqueue |
| Interface | React, xyflow, TanStack, Radix, Tailwind, CodeMirror | Permissive and widely used |
| Expressions | JSONata | Not a general-purpose language |
| AI | Vercel AI SDK behind our own interface. Ollama first, cloud optional | Local by default, provider-neutral |
| Deployment | Docker Compose | One command on any machine with Docker |

Redis is left out on purpose. Add it only if measurement shows Postgres is the bottleneck.

## Appendix A. Pinned commits

- ComposioHQ/composio `7284de38c5` (2026-12-22)
- DaKheera47/job-ops `606062d54b` (2026-12-18)
- FlowiseAI/Flowise `9291856d1e` (2026-08-13)
- GodsScion/Auto_job_applier_linkedIn `e0b2401a7a` (2026-09-10)
- Gsync/jobsync `f51ca8ba28` (2026-12-21)
- Infisical/infisical `aa8ffa1505` (2026-12-22)
- NangoHQ/nango `128fefa0a1` (2026-12-22)
- PipedreamHQ/pipedream `0241cc942c` (2026-12-17)
- activepieces/activepieces `0ab0b9b60c` (2026-12-22)
- amruthpillai/reactive-resume `0d44d18061` (2026-12-18)
- automatisch/automatisch `41f3c56a16` (2026-01-15)
- bytechefhq/bytechef `c76561a00f` (2026-12-23)
- dbos-inc/dbos-transact-ts `3784f4994a` (2026-12-17)
- docling-project/docling-serve `0c53a1ab39` (2026-12-15)
- feder-cr/Jobs_Applier_AI_Agent_AIHawk `5684a4c53d` (2026-12-22)
- graphile/worker `14b3146962` (2026-12-18)
- grnhse/greenhouse-api-docs `ae7041d3f5` (2026-12-03)
- haomingkoo/job-hunter-sg `bd709df9e2` (2026-11-15)
- hatchet-dev/hatchet `39167a2d20` (2026-12-22)
- hey-api/hey-api `d6ba11fd9a` (2026-10-01)
- hey-api/openapi-ts `d6ba11fd9a` (2026-10-01)
- huginn/huginn `8ae044da1c` (2026-12-21)
- inngest/inngest `5bba5b181d` (2026-12-22)
- kestra-io/kestra `f5e1c74216` (2026-12-22)
- langgenius/dify `f60a477b28` (2026-12-23)
- laverdet/isolated-vm `ce1a2e6b86` (2026-12-12)
- lever/postings-api `f61aac5831` (2026-04-23)
- mwilliamson/mammoth.js `1ab0bb5cb7` (2026-12-13)
- n8n-io/n8n `f801b8b88e` (2026-12-23)
- node-red/node-red `3d7a7c4b74` (2026-12-18)
- openbao/openbao `dea3e2b824` (2026-12-22)
- opengovsg/careersgovsg-jobs-data `3469659f36` (2026-12-23)
- openops-cloud/openops `cde67ee862` (2026-12-22)
- postalsys/imapflow `91af1de2cd` (2026-12-23)
- reactive-resume/reactive-resume `0d44d18061` (2026-12-18)
- readmeio/oas `badcf31093` (2026-12-22)
- restatedev/restate `c9ec13e60e` (2026-12-21)
- retejs/rete `2aae199501` (2025-06-30)
- career-ops-hq/career-ops `ea1dfb3baf` (2026-12-22)
- scalar/scalar `63c27efece` (2026-12-21)
- simstudioai/sim `22dba71ac5` (2026-12-23)
- speedyapply/JobSpy `c1be997b61` (2026-11-20)
- srbhr/Resume-Matcher `7a9fd39288` (2026-12-22)
- strelov1/freehire `56e6711d33` (2026-12-22)
- superglue-ai/superglue `46f30f1b66` (2026-10-27)
- taskforcesh/bullmq `2720fb36eb` (2026-12-23)
- temporalio/sdk-typescript `6f35fd2af3` (2026-12-21)
- temporalio/temporal `10bd54ec43` (2026-12-23)
- timgit/pg-boss `6d6e49e544` (2026-12-21)
- triggerdotdev/trigger.dev `33ff850594` (2026-12-16)
- unjs/unpdf `d4984091d2` (2026-12-12)
- usebruno/bruno `51f1a3ce20` (2026-12-23)
- windmill-labs/windmill `dd4337e843` (2026-12-21)
- xitanggg/open-resume `4f8255a2c7` (2024-10-29)
- xyflow/xyflow `69efc8ec49` (2026-12-21)
