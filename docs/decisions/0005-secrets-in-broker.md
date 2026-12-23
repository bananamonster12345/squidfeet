# ADR 0005. Connectors never hold secrets by default

Status: accepted, 2026-12-23

**Decision.** Third-party code runs in a separate container without database access or keys. It asks the broker to make requests. The broker checks the grant and host, adds the secret, and records the call.

**Alternatives.** Passing tokens to connector code is simpler and is what most platforms do, but a malicious connector could then send them anywhere it can reach.

**Consequences.** Adapted Activepieces code sometimes needs the token itself. Such connectors are labelled and get one credential only.
