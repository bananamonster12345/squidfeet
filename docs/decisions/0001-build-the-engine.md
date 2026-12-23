# ADR 0001. Build the engine, do not fork

Status: accepted, 2026-12-23

**Context.** We need durable steps, parallel branches, a visual graph, a full trace and a permissive licence.

**Decision.** Write our own scheduler and step state machine. Fork nothing.

**Alternatives.** Fork Activepieces: fastest, but its sequential flow and single-file log are what we want to change. Temporal: strongest guarantees, but needs a cluster and code-defined workflows. DBOS: good library, but workflows are functions and features are moving to a proprietary package. Windmill: closest design, AGPL.

**Consequences.** Correctness is our burden, so property-based tests and fault injection are mandatory. Reconsider if Phase 2 cannot meet its acceptance criteria.
