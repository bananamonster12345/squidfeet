# Squidfeet

A self-hosted workflow automation platform whose every step can be inspected. The first application will be career automation for Singapore.

**Status:** you can draw workflows that start by themselves, on a schedule or from a webhook, call other services over HTTP and the tools of other MCP servers, with encrypted credentials, go through lists, retry, and ask you before they continue. You see what each step did, and can run it again from any step. Claude and other AI apps can build and run workflows through the [MCP server](docs/mcp.md). **Ready-made connectors and OAuth logins are not there yet.** See [progress](docs/progress.md).

```sh
docker compose up -d --build --wait
docker compose logs app    # shows the setup code
```

Then open http://localhost:8600. [Setup](docs/setup.md) covers settings, updates and a forgotten password. [Backup](docs/backup.md) covers backup and restore.

## Documents
- [How the engine runs a workflow, and all step types](docs/engine.md)
- [Use Squidfeet from Claude and other AI apps](docs/mcp.md)
- [Progress](docs/progress.md) and [roadmap](docs/development-roadmap.md)
- [Architecture](docs/architecture.md), [threat model](docs/threat-model.md) and [decisions](docs/decisions/)
- [Research report](docs/research-report.md) and [licence report](docs/licence-report.md), with the experiments in [`spikes/`](spikes/README.md)

## Code
- `crates/engine`: the rules of the workflow engine, without database or network
- `crates/server`: the server, in Rust, with the database schema
- `web`: the interface, in TypeScript with React
- `deploy`, `compose.yaml`, `Dockerfile`: installation, backup and restore
- `e2e`, `scripts`: browser tests, acceptance test and licence check

## Licence
[Apache-2.0](LICENSE). CI allows only the dependency licences listed in [`deny.toml`](deny.toml) for Rust and [`licence-policy.json`](licence-policy.json) for JavaScript. The Docker image contains the licence texts of both.
