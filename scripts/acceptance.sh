#!/usr/bin/env bash
# Proves the acceptance criteria on a new install, in a separate Docker project.
# It removes only the project that it creates.
set -euo pipefail
cd "$(dirname "$0")/.."

export COMPOSE_PROJECT_NAME=squidfeet-acceptance PORT="${ACCEPTANCE_PORT:-8650}"
export E2E_URL="http://localhost:$PORT" BACKUP_DIR
# HTTP steps may reach the app container, but not the database next to it.
export ALLOWED_PRIVATE_HOSTS=app E2E_ALLOWED=http://app:8600 E2E_BLOCKED=http://db:5432
BACKUP_DIR=$(mktemp -d)
compose() { docker compose --profile tools "$@"; }
trap 'compose down -v --remove-orphans >/dev/null 2>&1; rm -rf "$BACKUP_DIR"' EXIT
compose down -v --remove-orphans >/dev/null 2>&1

step() { printf '\n== %s\n' "$1"; }
must_fail() { if "$@"; then echo "This should have failed: $*" >&2; exit 1; fi; }

step 'A new install starts with one command'
docker compose up -d --build --wait
SETUP_CODE=$(docker compose logs app | sed -n 's/.*Setup code: //p')
export SETUP_CODE

step 'The interface works'
npx playwright test -c e2e/playwright.config.ts

step 'A backup is written'
docker compose exec db psql -U squidfeet -qc "INSERT INTO access_key (user_id, name, key_hash, level) SELECT id, 'old', 'x', 'read' FROM app_user"
docker compose run --rm backup
file=$(basename "$BACKUP_DIR"/*.dump)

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
docker compose up -d --wait
E2E_RESTORED=1 npx playwright test -c e2e/playwright.config.ts

step 'All acceptance checks passed'
