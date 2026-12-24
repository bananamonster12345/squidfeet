# How the engine runs a workflow

The rules are in `crates/engine`, which has no database and no network. `crates/server/src/worker.rs` stores the results and claims the work.

## A run
1. **Run** freezes the saved draft as a version, unless the last version is the same. Later edits do not change the run.
2. The start step is queued. Four workers in the server take queued steps, oldest first.
3. When a step ends, one database transaction saves its result, decides which steps follow, and queues them.
4. The run is **done** when no step is open. It **fails** when a step fails. Steps that are still open are then cancelled.

Independent branches run at the same time.

## Which step runs next
A connection is *live* if its source step ended on that output, and *dead* if the source ended on another output or did not run. A step runs when all of its incoming connections are decided and at least one is live. If all are dead, the step is marked **not taken**, and its own connections become dead. A Join therefore never waits for a branch that was not taken.

## After a crash
- A worker holds a step for at most 30 seconds, its *lease*. If the server stops, the step continues after the lease ends, so recovery can take up to 30 seconds.
- A step with a saved result never runs again. A step that was cut off before its result was saved runs again from the beginning. The current step types only calculate, so this has no outside effect. Steps with outside effects follow [ADR 0003](decisions/0003-effect-classes.md) and arrive in Phase 3.
- Each claim has an attempt number, and only the latest attempt can save. A worker that was slow instead of dead cannot overwrite a newer result.
- A step that is interrupted five times fails, because it probably causes the crashes.
- Delays and approvals are rows in the database. Waiting uses no memory and survives a restart.

## Limits
| What | Limit |
|---|---|
| Steps in a workflow | 200 |
| Data of one step | 1 MB |
| Work for one expression | 200,000 units, about a millisecond |
| Delay | 1 second to 30 days |
| Circles | Refused |

# Steps

| Step | Does | Continues on |
|---|---|---|
| Start | Begins the run with the JSON you enter | the next step |
| Set data | Builds an object from the listed fields | the next step |
| Condition | Passes its input on unchanged | `true` or `false` |
| Join | Waits for all live branches. Gives an object with one entry for each of them, named by step ID | the next step |
| Delay | Passes its input on after the time you set | the next step |
| Approval | Shows a message and its input, then waits for you | `approved` or `rejected` |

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
- A Condition takes the expression without brackets: `input.salary >= 5000 and "Rust" in input.skills`.
- A missing name is an error, never an empty value. For an optional value, write `input.note | default("none")`.

## Approvals
The page shows a message and the data that continues, with a hash of both. Your answer names that hash. If the stored content no longer matches it, the server refuses the answer. The activity log records who decided, what, and the hash.
