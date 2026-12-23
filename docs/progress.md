# Progress

| Phase | Status | Evidence |
|---|---|---|
| 0. Research and architecture | Complete, accepted 2026-12-23 | [Research](research-report.md), [decisions](decisions/) |
| 1. Foundation | Built, in review | Tests below, `scripts/acceptance.sh` |
| 2 to 8 | Not started | None |

## Phase 1 acceptance

| Criterion | Proof |
|---|---|
| A clean clone starts with one command | `scripts/acceptance.sh`, first step |
| A wrong password is rate limited | `crates/server/tests/api.rs`, also with 12 parallel guesses, and in the browser |
| A backup restores into an empty database | `scripts/acceptance.sh`, then signs in to the restored account |
| CI blocks a GPL dependency | `cargo deny check` for Rust, `check-licences.test.mjs` and `npm run licences` for JavaScript |

There is no workflow engine yet. The interface shows only what works: Overview, Activity and Settings.

## Next
Phase 2, the workflow engine and canvas. See the [roadmap](development-roadmap.md).

## Open question
- Request written permission from MyCareersFuture?

## Not verified yet
- Live calls to Greenhouse, Lever, Ashby and Adzuna's Singapore endpoint.
- SmartRecruiters access without a key.
- Whether Adzuna treats a private dashboard as personal use.
- Google "Personal" project type with a Gmail scope, end to end.
- Step latency under load.
- Phase 1 on Windows and macOS, on ARM processors, and behind a reverse proxy.
