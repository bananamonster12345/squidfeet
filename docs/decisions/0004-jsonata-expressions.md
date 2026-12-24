# ADR 0004. JSONata for expressions

Status: reopened, 2026-12-23, by [ADR 0011](0011-rust-server.md). The reference JSONata implementation is JavaScript. Phase 2 starts by testing candidates that run in Rust, such as CEL, JMESPath and JSONata ports, with the attacks and the endless expression described below.

**Context.** n8n's JavaScript-like expressions led to CVE-2025-68613 and then CVE-2026-25049.

**Decision.** Use JSONata, with time and size limits. JavaScript is available only in the code node, which runs in the isolated runner.

**Known risks.** JSONata is not immune: [CVE-2024-27307](https://nvd.nist.gov/vuln/detail/CVE-2024-27307) let a malicious expression pollute the JavaScript `Object` prototype (fixed in 1.8.7 and 2.0.4). An endless recursive expression also ran until I killed it after 8 seconds. Evaluation therefore needs its own worker thread, frozen prototypes and a hard time limit.

**Consequences.** Users learn a small query language. The editor needs good autocomplete.
