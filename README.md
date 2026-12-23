# Squidfeet

A self-hosted workflow automation platform whose every step can be inspected. The first application will be career automation for Singapore.

**Status: Phase 1 of 8.** You can install it, sign in, check the server's health, and back it up. **It cannot run workflows yet.** That is Phase 2.

```sh
docker compose up -d --build --wait
docker compose logs app    # shows the setup code
```

Then open http://localhost:8600. [Setup](docs/setup.md) covers settings, updates and a forgotten password. [Backup](docs/backup.md) covers backup and restore.

## Documents
- [Progress](docs/progress.md) and [roadmap](docs/development-roadmap.md)
- [Architecture](docs/architecture.md), [threat model](docs/threat-model.md) and [decisions](docs/decisions/)
- [Research report](docs/research-report.md) and [licence report](docs/licence-report.md), with the experiments in [`spikes/`](spikes/README.md)

## Code
- `crates/server`: the server, in Rust, with the database schema
- `web`: the interface, in TypeScript with React
- `deploy`, `compose.yaml`, `Dockerfile`: installation, backup and restore
- `e2e`, `scripts`: browser tests, acceptance test and licence check

## Licence
[Apache-2.0](LICENSE). CI allows only the dependency licences listed in [`deny.toml`](deny.toml) for Rust and [`licence-policy.json`](licence-policy.json) for JavaScript. The Docker image contains the licence texts of both.
