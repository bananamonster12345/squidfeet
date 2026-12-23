# ADR 0003. Declare side effects, do not promise exactly-once

Status: accepted, 2026-12-23

**Context.** In experiment A2 the external effect ran twice although our state stayed exact.

**Decision.** Every action is `read`, `idempotent` or `non_repeatable`. The last kind goes to `uncertain` after a crash and waits for a person. The default is `non_repeatable`.

**Consequences.** Occasional manual questions, in exchange for never silently sending twice.
