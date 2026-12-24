# ADR 0010. Foundation choices

Status: accepted, 2026-12-23

**Decisions and reasons.**
- **Server-side sessions, not signed tokens.** A session can then be ended at once. The database holds only a SHA-256 hash of each 256-bit random token.
- **Argon2id, 19 MiB, 2 passes, 1 lane,** the [OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html) minimum. At most four hashes run at once, so a flood of sign-ins cannot exhaust memory.
- **Attempts are counted before the password check,** under a lock for each key. Counting afterwards lets parallel guesses through.
- **Strict `Host` and `Origin` checks instead of CSRF tokens.** `Host` stops DNS rebinding, and `Origin` stops cross-site requests. A missing `Origin` is refused.
- **npm install scripts are off,** and images, CI actions and downloaded tools are pinned by hash.

**Consequences.** Command-line clients must send an `Origin` header until API keys exist.
