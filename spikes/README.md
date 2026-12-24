# Experiments

Throwaway code that tests assumptions. It is not part of the platform.
A to E ran on 2026-12-23 with Node 22.24, PostgreSQL 16, pg-boss 12.43 and undici 8.14.

## A. Crash recovery (`drive.mjs`, `worker.mjs`)
```
jobs after rollback: 0
worker 1 died: SIGKILL [{"node":"a","status":"ok"},{"node":"b","status":"pending"}]
recovered after s: 4.214  a, b and c all ok
side effects: a,b,b,c
```
The step `b` effect happened twice. State is exact, external effects are at least once.

## B. Connector reuse (`ap.mjs`)
Uses npm packages `@activepieces/piece-http`, `piece-gmail` and `piece-greenhouse`, unpacked in `/tmp/npmx`.
```
gmail actions 37 triggers 4 auth OAUTH2,CUSTOM_AUTH
http actions 2 triggers 0
run -> {"status":200, ... "body":{"got":"GET","h":"1"}
greenhouse actions 8 triggers 6 auth OAUTH2
```
Only the HTTP action was executed.

## C. SSRF guard (`ssrf.mjs`)
Loopback (decimal, hex, IPv6, IPv4-mapped), private, link-local, carrier-grade NAT and NAT64 targets were blocked, as was a name whose second DNS answer was private. With only the lookup check, `http://127.0.0.1` was **reached**.

## D. Licence scan (`licence-scan.py`, `licence-scan-package.json`)
357 packages installed. Results are in `../docs/licence-report.md`.

## E. JSONata limits
Expressions `constructor`, `__proto__`, `$constructor` and `$toString.constructor("return process")()` returned undefined. `($f:=function($n){$f($n+1)};$f(1))` did not stop and was killed after 8 seconds.

## F. Expression languages for Rust (`expressions/`)
Run on 2026-12-24 with `cargo build --release`, then `python3 run.py` in that folder. MiniJinja stopped every attack within 1 ms and 9 MB. The results are in [ADR 0004](../docs/decisions/0004-minijinja-expressions.md).
