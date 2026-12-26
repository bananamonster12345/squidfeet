# Threat model

Status: accepted, 2026-12-23. Method: assets, trust boundaries, then threats with a control and a **test** for each. A control without a test is only an intention.

## Assets

1. Stored credentials, above all mail and API tokens.
2. Resume, contact details, messages and salary data.
3. The ability to act as you: send mail, submit applications.
4. The integrity of traces and approvals.

## Trust boundaries

| ID | Boundary | Rule |
|---|---|---|
| B1 | Browser to API | Authenticated, origin-checked |
| B7 | AI app to MCP server | An access key with a level. The app may be misled by what it reads |
| B2 | Internet to webhooks | Hostile until verified |
| B3 | Broker to runner | Runner is hostile. It has no database access and no keys |
| B4 | Platform to external network | Only through the egress proxy |
| B5 | External text to AI | Text is data, never instructions |
| B6 | Prepared content to external action | Only through an approval tied to a content hash |

## Invariants

- **I1** A secret value never appears in a trace, log, error or export.
- **I2** A step can use a credential only with an explicit grant for that workflow and connector.
- **I3** No `non_repeatable` career action runs without a matching, unexpired approval.
- **I4** No request reaches a private, loopback or link-local address unless it is allow-listed.
- **I5** Every external request has a trace record.
- **I6** A generated document contains no employer, title, date, number or skill that is missing from the approved facts.

## Threats

| # | Threat | Control | Test | Phase |
|---|---|---|---|---|
| T1 | Malicious connector steals credentials | Broker injects secrets. Host allow-list. Runner has no secrets | Hostile test connector tries environment, disk, database and other hosts | 3, 4 |
| T2 | SSRF to local services such as Docker, Ollama or router pages | Check literal IPs and resolved addresses at the moment of connecting, follow redirects on the same host only. Exceptions must be named in the server settings. An egress proxy as the second layer is planned | Address table from experiment C, plus rebinding and redirects | 3 |
| T3 | Expression escape to code execution | A restricted expression language, limits, no JavaScript evaluation | Prototype and constructor payloads, slow expressions | 2 |
| T4 | Prompt injection in a job advert or email | Fixed graph, schema-checked output, no tools in AI steps, provenance on approvals | A corpus of injection attempts. Assert that no new action appears | 6, 7 |
| T5 | Duplicate submission after a crash | Effect classes, `uncertain` state, unique key per job and candidate | Kill the worker at each point around the action | 2, 7 |
| T6 | Approval changed after viewing | Approval stores the content hash | Modify after approval and expect refusal | 2, 7 |
| T7 | Database or backup stolen | AES-256-GCM envelope encryption. The master key is stored elsewhere | Search a dump for known secrets | 3 |
| T8 | Ciphertext swapped between records | Credential ID and owner bound as authenticated data | Swap rows and expect decryption to fail | 3 |
| T9 | Secret leaks through traces | Redaction before writing, including encoded forms | Canary secrets placed in headers, bodies, URLs and errors | 3, 4 |
| T10 | Forged or replayed webhook | HMAC, constant-time compare, timestamp window, nonce | Replay, altered body, old timestamp | 3 |
| T11 | Another website drives the local app (CSRF, DNS rebinding) | Strict Host and Origin checks, SameSite cookies | `crates/server/tests/api.rs` | 1 |
| T12 | Hostile PDF or DOCX | Parse in the runner with size, time and memory limits | Zip bomb, malformed files | 5 |
| T13 | Poisoned dependency | Lockfile, install scripts off, pinned versions, scan | CI check | 1 |
| T14 | Audit log edited | Hash chain, exported head | Edit a row and expect verification to fail | 4 |
| T15 | Runaway workflow or AI cost | Limits on concurrency, duration, requests and tokens | Endless-loop workflow | 2, 6 |
| T16 | Text in a run misleads an AI app that uses the MCP server | Three levels of access keys. No tool can approve, decide or delete. Each change is logged with the key. A key that can build remains powerful, see [mcp.md](mcp.md) | `a_key_allows_only_its_level` | MCP |
| T17 | An access key is stolen, or a website uses the MCP server | Only hashes are stored, keys stay out of the log, deletion works at once. The browser login does not count, and a foreign Origin or Host is refused | `only_a_valid_key_opens_the_server` | MCP |

## Not protected against

- An attacker with administrator rights on the host, who can read process memory.
- Loss of the master key. Encrypted credentials are then unrecoverable, so key backup is part of setup.
- A provider misusing data you chose to send to it.
- Deletion of the newest audit entries, if the exported head was not saved.
