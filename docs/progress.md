# Progress

| Phase | Status | Evidence |
|---|---|---|
| 0. Research and architecture | Complete, accepted 2026-12-23 | [Research](research-report.md), [decisions](decisions/) |
| 1. Foundation | Complete, merged 2026-12-24 | Tests below, `scripts/acceptance.sh` |
| 2. Workflow engine, part 1: draw and run | Built, in review | Tests below |
| Automation: schedules, webhooks, HTTP step, retries, error path, stop | Built, in review | Tests below |
| MCP server: AI apps list, build, run and inspect workflows | Built, in review | Tests below |
| Encrypted credentials for HTTP steps | Built, in review | Tests below |
| MCP client: a step uses tools of other MCP servers | Built, in review | Tests below |
| Loops, replay, import and export | Built, in review | Tests below |
| Rest of phases 3 and 4, and 5 to 8 | Not started | [New order](development-roadmap.md) |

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

## Automation acceptance

| Criterion | Proof |
|---|---|
| A crash neither loses nor repeats a scheduled run | `a_crash_neither_loses_nor_repeats_a_scheduled_run` |
| Clock changes neither skip nor repeat a run | `cron.rs`, New York in March and November 2027 |
| A request that must not repeat is never sent twice by itself (T5) | `a_crash_never_sends_a_request_twice` kills the worker at each of the 10 points of a run and counts what the other server received |
| Private addresses are refused (T2) | 19 notations in `http.rs`, and in the browser test an attempt to reach the database container |
| A flood of webhooks stops at a limit (T15) | `a_webhook_starts_the_active_version` |
| It works with the real clock | The browser test waits for a schedule to start a run |

## MCP server acceptance

| Criterion | Proof |
|---|---|
| The official MCP client builds, corrects, runs and stops a workflow, in the new and the old protocol style | `the_official_client_builds_and_runs_a_workflow` |
| Claude Code connects | Checked by hand on 2026-12-26 with version 2.1.358: `claude mcp get` reports “Connected”, and a wrong key is reported as such |
| A key does only what its level allows, and nothing that needs a person (T16) | `a_key_allows_only_its_level` |
| Other websites cannot use it (T17) | `only_a_valid_key_opens_the_server` |
| The rules of the protocol | `the_protocol_rules_are_followed` |
| The guide for AI apps has no mistakes in its example | `the_guide_is_right` |
| A person sees and approves what an AI app built | Browser test |

## Credentials acceptance

| Criterion | Proof |
|---|---|
| A planted secret appears nowhere in the database (T9) | `a_planted_secret_reaches_only_the_service`: 4 kinds, a service that repeats the secret, all tables searched |
| A stolen backup or log reveals no secret (T7) | `scripts/acceptance.sh` searches both |
| Changed or swapped records are refused (T8) | `a_changed_or_swapped_record_is_not_used`, and each changed byte in `vault.rs` |
| No permission, no secret, also if it is taken away during a run | `a_credential_needs_permission_and_the_right_host` |
| An AI app cannot give permission | `wrong_input_is_explained_and_an_ai_app_cannot_give_permission` |
| Credentials work after a move to a new computer | `scripts/acceptance.sh` restores the backup and the master key, then runs the workflow |

## MCP client acceptance

| Criterion | Proof |
|---|---|
| Works with the official server library, in the new and the old protocol, with and without sessions, with JSON and streams | `a_workflow_calls_tools_in_every_protocol_style` |
| Works with an older server | Checked by hand on 2026-12-26 with the official Python library 1.12.4 from 2025, with and without sessions |
| A tool that must not repeat is never called twice by itself | `a_tool_whose_answer_was_lost_is_not_called_again_by_itself` |
| A login goes only where it may, and is hidden | `a_login_goes_only_where_it_may_and_is_hidden` |
| The editor connects, shows the tools and builds their form | Browser test |

## Loops, replay, import and export acceptance

| Criterion | Proof |
|---|---|
| A crash at any point of a loop changes nothing | `a_crash_at_any_point_of_a_loop_changes_nothing` stops the worker at each of the 78 points of a run with a loop in a loop and approvals |
| Items neither get lost nor run twice with many workers | `many_workers_share_a_nested_loop` |
| Every step belongs to one level of loops | Random trees in `crates/engine/tests/rules.rs` |
| Stopping a run stops everything below it | `stopping_a_run_stops_everything_below_it` |
| Stopping or deleting never blocks the workers | `stopping_and_deleting_never_block_the_workers`, which found two deadlocks while this was built |
| A corrected step runs again with the old results, and approvals are asked again | `a_corrected_step_runs_again_with_the_old_results` |
| A file contains no secret, and importing gives no permission | `a_workflow_file_names_credentials_without_secrets` |
| A person builds a loop, corrects a failed item, repeats the run, and copies the workflow | Browser test |

## Next
The remaining parts of phases 3 and 4, and the career application. See the [order](development-roadmap.md).

## Open question
- Request written permission from MyCareersFuture?

## Not verified yet
- Live calls to Greenhouse, Lever, Ashby and Adzuna's Singapore endpoint.
- SmartRecruiters access without a key.
- Whether Adzuna treats a private dashboard as personal use.
- Google "Personal" project type with a Gmail scope, end to end.
- An MCP server on the internet. This development environment cannot reach one.
- A credential with a real outside service. The tests use a local one.
- A conversation in which Claude builds a workflow by itself. Claude Desktop and other AI apps.
- Automated tests on Windows and macOS, on ARM processors, and behind a reverse proxy.
