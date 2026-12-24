# ADR 0011. Rust for the server, TypeScript for the interface

Status: accepted, 2026-12-23. Replaces the recommendation in section 11 of the [research report](../research-report.md).

**Decision.** The server, engine and broker are written in Rust, with axum for HTTP, sqlx for PostgreSQL and tokio for concurrency. The web interface stays in TypeScript with React, because xyflow, the workflow canvas, is a React library. We did not evaluate Rust alternatives for the canvas.

**What it improves.**
- The compiler rejects data races and unhandled cases, which matters in a scheduler. A step state such as `uncertain` cannot be forgotten in a `match`.
- `unsafe` code is forbidden in our own crates.
- The server is one static program in an image without a shell or package manager, so there is less to attack.

**What it costs.**
- pg-boss is a JavaScript library. We write the queue ourselves: step rows claimed with `FOR UPDATE SKIP LOCKED`. The rule from ADR 0002 stays, that a step result and its next jobs are saved in one transaction.
- JSONata's reference implementation is JavaScript, so [ADR 0004](0004-minijinja-expressions.md) was decided again.
- Activepieces connectors and most ATS libraries are TypeScript. They can still run in the isolated runner of Phase 4, which then needs a Node.js image.
- Compiling is slower, and fewer people can contribute to two languages.

**Not claimed.** Speed is not a reason. Workflow steps mostly wait for networks and the database, and we have measured no difference.
