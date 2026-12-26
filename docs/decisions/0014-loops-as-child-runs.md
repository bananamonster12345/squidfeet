# ADR 0014. Each item of a loop is a run

Status: accepted, 2026-12-26

**Decision.** The step “Loop” starts one run for each item of its list, below the run that contains the loop. Such a run goes only through the steps after the output `each`. The connections still form a graph without circles.

**Why not a connection back to the start of the loop, as in n8n.** Every rule of the engine relies on a graph without circles: which step is ready, when a run is done, that a finished step never runs again. With a way back, each of them would need an iteration number, and so would the tables, the approvals and the page. A person could also draw a circle that never ends.

**What follows from it.** Everything that a run can do works in a loop without new code: approvals for a single item, delays, retries, unclear requests, recovery after a crash, and loops inside loops. The price is one more row and a few more transactions for each item.

**How a loop continues.** While the loop waits, its row holds the list. When an item ends, a second transaction marks it as counted and starts the next item, or ends the loop with all results. If the server stops in between, the item is still not marked, so the next worker finds it. Locks go only from the outer run to the inner one, so two runs cannot block each other. This replaces the “iteration path” that the [architecture](../architecture.md) planned.

**A failing item** stops the other items and fails the loop step. A single step inside the loop can have an `error` output instead, and the loop then goes on.

**Replay.** A new run copies the recorded results of the steps before the chosen one. A result is copied only if the step has the same type and is still reached in the same way. Approvals are never copied, because what follows them may be different now. Items cannot be replayed alone, because the loop above them has already ended with their results.
