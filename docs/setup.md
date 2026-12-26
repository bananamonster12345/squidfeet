# Setup

You need Docker with Compose v2.24 or later. Nothing else is installed on your computer.

```sh
docker compose up -d --build --wait
docker compose logs app
```

The first build compiles the server and takes a few minutes. Later ones reuse most of it.

The log shows a setup code. Open http://localhost:8600, enter the code and create the owner account. The code proves that you control the server, so nobody else on the network can claim it first. It changes on every start until an account exists.

The database password is random. It is created on the first start and kept in the `secrets` volume. You never need to type it. The master key, which encrypts your credentials, is created the same way in the `master-key` volume. **[Save a copy of it](backup.md#save-the-master-key-once) when you store your first credential.** `docker compose down -v` deletes both volumes.

## Settings

Copy `.env.example` to `.env` to change the port, address, backup folder, log level, the private hosts that HTTP steps may reach, or how long runs are kept. Then run `docker compose up -d`.

### Use from another device

By default only this computer can connect. The app also refuses any address other than `PUBLIC_URL`. This stops hostile websites from reaching it through your browser.

To allow other devices, put a reverse proxy with HTTPS in front, such as Caddy, and set `PUBLIC_URL=https://the.address.you.type`. The proxy must pass the original `Host` header. Session cookies are then marked `Secure`.

If you set `BIND_ADDRESS=0.0.0.0` without HTTPS, your password crosses the network unencrypted.

### Webhooks from the internet
A webhook address starts with `PUBLIC_URL`, and the app refuses requests under any other name. A service on the internet can reach it only if your reverse proxy lets it in. If you want to expose nothing else, let the proxy pass only addresses that start with `/hooks/`.

## Forgotten password

```sh
docker compose exec app /squidfeet reset-password
```

This prints a new random password, ends every session and clears the attempt limit. Access keys of AI apps keep working. If somebody else may have had your password, also check them under Settings.

## Update

```sh
docker compose run --rm backup
git pull
docker compose up -d --build --wait
```

Database changes are applied at start. There is no automatic downgrade, so take the backup first.

## Known limits

- One account, the owner. Roles arrive in Phase 4.
- Sign-in allows 5 attempts in 15 minutes for each username and network address. Behind Docker or a proxy, all visitors share one address, so someone else's failed attempts can block you too. The recovery command above clears the block.
- A session ends after 7 days without use, and after 30 days in any case.

## Development

You need [rustup](https://rustup.rs), Node.js 22.18 or later, and Docker for a test database. The server runs on Linux and macOS. On Windows, use WSL for development.

```sh
npm ci
docker run -d --name squidfeet-testdb -e POSTGRES_PASSWORD=postgres -p 127.0.0.1:55432:5432 postgres:17-alpine
export DATABASE_URL=postgres://postgres:postgres@127.0.0.1:55432/postgres
cargo test && cargo clippy --all-targets
npm run typecheck && npm test && npm run licences
```

Each server test creates its own database. To run the app, use two terminals. The interface reloads by itself:

```sh
openssl rand -hex 32 > ../squidfeet-dev-key      # once
MASTER_KEY_FILE=../squidfeet-dev-key DATABASE_URL=postgres://postgres:postgres@127.0.0.1:55432/postgres PUBLIC_URL=http://localhost:8601 cargo run
npm run dev        # then open http://localhost:8601
```

`scripts/acceptance.sh` builds the images and tests a new install, including backup and restore. It uses its own Docker project and removes it afterwards. It needs `npx playwright install chromium-headless-shell` once.
