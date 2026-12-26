#!/usr/bin/env bash
# Proves the acceptance criteria on a new install, in a separate Docker project.
# It removes only the project that it creates.
set -euo pipefail
cd "$(dirname "$0")/.."

export COMPOSE_PROJECT_NAME=squidfeet-acceptance PORT="${ACCEPTANCE_PORT:-8650}"
export E2E_URL="http://localhost:$PORT" BACKUP_DIR
export E2E_SECRET=planted-secret-for-the-acceptance-test
# HTTP steps may reach the app container, but not the database next to it.
export ALLOWED_PRIVATE_HOSTS=app,tools E2E_TOOLS=http://tools:8000/mcp E2E_ALLOWED=http://app:8600 E2E_BLOCKED=http://db:5432
BACKUP_DIR=$(mktemp -d)
master_key=$(mktemp)
compose() { docker compose --profile tools "$@"; }
trap 'docker rm -f squidfeet-acceptance-tools >/dev/null 2>&1; compose down -v --remove-orphans >/dev/null 2>&1; rm -rf "$BACKUP_DIR" "$master_key"' EXIT
compose down -v --remove-orphans >/dev/null 2>&1

step() { printf '\n== %s\n' "$1"; }
must_fail() { if "$@"; then echo "This should have failed: $*" >&2; exit 1; fi; }

step 'A new install starts with one command'
docker compose up -d --build --wait
SETUP_CODE=$(docker compose logs app | sed -n 's/.*Setup code: //p')
export SETUP_CODE

step 'The interface works'
# Another MCP server in the same network.
node_image=$(sed -n 's/^FROM \(node:[^ ]*\).*/\1/p' Dockerfile)
docker run -d --name squidfeet-acceptance-tools --network "${COMPOSE_PROJECT_NAME}_default" --network-alias tools \
  -v "$PWD/e2e/mcp-server.mjs:/server.mjs:ro" "$node_image" node /server.mjs 8000 >/dev/null
npx playwright test -c e2e/playwright.config.ts
docker rm -f squidfeet-acceptance-tools >/dev/null

step 'A backup is written'
docker compose exec db psql -U squidfeet -qc "INSERT INTO access_key (user_id, name, key_hash, level) SELECT id, 'old', 'x', 'read' FROM app_user"
docker compose run --rm backup
file=$(basename "$BACKUP_DIR"/*.dump)

step 'Neither the backup nor the log holds a stored secret'
docker compose run --rm --entrypoint sh backup -c "pg_restore -f - /backups/$file" > "$BACKUP_DIR/plain.sql"
grep -q 'Acceptance service' "$BACKUP_DIR/plain.sql"
must_fail grep -q "$E2E_SECRET" "$BACKUP_DIR/plain.sql"
docker compose logs app > "$BACKUP_DIR/app.log"
must_fail grep -q "$E2E_SECRET" "$BACKUP_DIR/app.log"
docker compose exec -T app /squidfeet show-master-key > "$master_key"
grep -qxE '[0-9a-f]{64}' "$master_key"
must_fail docker compose exec -T db ls /run/squidfeet-master
must_fail docker compose run --rm --entrypoint ls backup /run/squidfeet-master
rm "$BACKUP_DIR/plain.sql" "$BACKUP_DIR/app.log"

step 'A restore refuses a running app, then existing data'
must_fail docker compose run --rm restore "$file"
docker compose stop app
must_fail docker compose run --rm restore "$file"

step 'A damaged backup leaves the data unchanged'
head -c 3000 "$BACKUP_DIR/$file" > "$BACKUP_DIR/damaged.dump"
must_fail docker compose run --rm restore damaged.dump --replace
docker compose exec db psql -U squidfeet -Atc 'SELECT count(*) FROM app_user' | grep -qx 1

step 'The backup replaces existing data'
docker compose run --rm restore "$file" --replace
docker compose exec db psql -U squidfeet -Atc 'SELECT count(*) FROM access_key' | grep -qx 0

step 'The backup restores into an empty database'
docker compose down -v
docker compose run --rm restore "$file"
must_fail docker compose run --rm -T restore-master-key <<< 'not a key'
docker compose run --rm -T restore-master-key < "$master_key"
docker compose up -d --wait
E2E_RESTORED=1 npx playwright test -c e2e/playwright.config.ts

step 'All acceptance checks passed'
