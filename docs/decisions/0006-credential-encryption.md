# ADR 0006. Built-in envelope encryption

Status: accepted, 2026-12-23

**Decision.** AES-256-GCM with a data key per credential, wrapped by a master key from a file outside the database. The credential ID and owner are authenticated data.

**Alternatives.** OpenBao is stronger for teams, but is a second critical service with its own unseal process. Keep it as an optional key provider.

**Consequences.** Setup must make you back up the master key.

## Details, 2026-12-26
- The hosts, the kind and the field name are authenticated data too. Somebody who can write to the database can therefore not redirect a secret to another host.
- The library is `aws-lc-rs`, which TLS already uses, so there is no new dependency. It picks random nonces itself.
- The master key is created on the first start in its own Docker volume. Only the app can read it. It never enters the backup folder, because a backup next to its key protects nothing. `show-master-key` prints it for your password manager.
- Each credential stores a short hash of its master key, so a wrong key gives a clear message instead of a vague error.
- The master key cannot be rotated yet. Replacing it means entering each secret again.
- Until connectors with third-party code exist (ADR 0005), the broker is a module of the server and not a separate process.
