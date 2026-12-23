# ADR 0006. Built-in envelope encryption

Status: accepted, 2026-12-23

**Decision.** AES-256-GCM with a data key per credential, wrapped by a master key from a file outside the database. The credential ID and owner are authenticated data.

**Alternatives.** OpenBao is stronger for teams, but is a second critical service with its own unseal process. Keep it as an optional key provider.

**Consequences.** Setup must make you back up the master key.
