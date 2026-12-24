# Progress

| Phase | Status | Evidence |
|---|---|---|
| 0. Research and architecture | Complete, accepted 2026-12-23 | [Research](research-report.md), [decisions](decisions/) |
| 1. Foundation | Complete, merged 2026-12-24 | Tests below, `scripts/acceptance.sh` |
| 2. Workflow engine, part 1: draw and run | Built, in review | Tests below |
| 2. Workflow engine, part 2: control | Not started | None |
| 3 to 8 | Not started | None |

## Phase 1 acceptance

| Criterion | Proof |
|---|---|
| A clean clone starts with one command | `scripts/acceptance.sh`, first step |
| A wrong password is rate limited | `crates/server/tests/api.rs`, also with 12 parallel guesses, and in the browser |
| A backup restores into an empty database | `scripts/acceptance.sh`, then signs in to the restored account |
| CI blocks a GPL dependency | `cargo deny check` for Rust, `check-licences.test.mjs` and `npm run licences` for JavaScript |

## Phase 2 acceptance, part 1

| Criterion | Proof |
|---|---|
| A kill at every transition gives the correct final state | `a_crash_at_any_point_changes_nothing` stops the worker at each of the 30 points of a run with every step type. The browser tests also kill the real container during 40 runs |
| Completed steps never rerun | Both tests count exactly one completed attempt for each step |
| A paused approval survives a restart | Same tests |
| Two branches overlap in time | `branches_overlap_in_time` |
| The rules are right for any graph | 2,000 random graphs compared with a simple reference, in `crates/engine/tests/rules.rs` |
| Expressions cannot stop the server (T3) | Ten hostile expressions in `crates/engine` |
| A changed approval is refused (T6) | `an_approval_whose_content_was_changed_is_refused` |

Measured on 2026-12-24 in the Docker installation on a small cloud machine: 5 kills during 40 runs with 4,080 steps cut off 11 attempts, and every step completed once. A step took 4.9 ms on average in a single run, including its two transactions.

## Next
Phase 2, part 2: schedules, loops, retries, timeouts, error handling, cancelling, replay from a step, import and export. T5 and T15 are finished there and in Phase 3, when steps with outside effects exist. See the [roadmap](development-roadmap.md).

## Open question
- Request written permission from MyCareersFuture?

## Not verified yet
- Live calls to Greenhouse, Lever, Ashby and Adzuna's Singapore endpoint.
- SmartRecruiters access without a key.
- Whether Adzuna treats a private dashboard as personal use.
- Google "Personal" project type with a Gmail scope, end to end.
- Automated tests on Windows and macOS, on ARM processors, and behind a reverse proxy.
