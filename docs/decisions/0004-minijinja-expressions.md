# ADR 0004. MiniJinja for expressions

Status: accepted, 2026-12-24. It replaces the choice of JSONata from 2026-12-23, whose reference implementation is JavaScript ([ADR 0011](0011-rust-server.md)).

**Context.** Expressions are written by users and may later come from imported workflows, so they are untrusted input. n8n's JavaScript-like expressions led to CVE-2025-68613 and then CVE-2026-25049. The language must offer no file, network or host access, and one expression must not be able to stop the server.

**Experiment.** `spikes/expressions` ran the same tasks and attacks in three Rust libraries on 2026-12-24. Each process had 3 GB of memory and 4 seconds.

| | MiniJinja 3.1.0 | `cel` 0.15.1 | `jsonata-rs` 0.16.0 |
|---|---|---|---|
| Licence | Apache-2.0 | MIT | Apache-2.0 |
| Limit on work | Built in ("fuel") | None | Time limit |
| Nested loops | Cannot be written in one expression | **Not stopped after 4 s** | Stopped at 500 ms |
| Endless recursion | Cannot be written | Cannot be written | Stopped after up to 756 ms, with 541 MB |
| Text or list that grows without end | Stopped, under 1 ms, 8 MB | Not stopped: 392 MB, 992 ms | Some stopped, up to 694 MB |
| 20,000 nested brackets | Refused | Refused | **Process aborted** (stack overflow) |
| Slow regular expression | No such function | Harmless | **Not stopped after 4 s** |
| Missing name | Error | Error | Silently empty |

**Decision.** MiniJinja, with 200,000 units of fuel for each value, only its built-in filters, and an error for every missing name. A value that consists of one `{{ … }}` keeps its type. Any other text is a template.

**Consequences.** The syntax is that of Jinja, which many people know from Ansible and Home Assistant. One expression cannot build a list of new objects. The Loop step in the second part of Phase 2 covers that case.
