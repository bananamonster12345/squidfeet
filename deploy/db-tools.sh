#!/bin/sh
# Runs inside the postgres image. See docs/backup.md.
set -eu
umask 077
PGPASSWORD=$(cat /run/squidfeet/db-password)
export PGPASSWORD

fail() { echo "$1" >&2; exit 1; }
admin() { psql -qAtX -v ON_ERROR_STOP=1 -d postgres "$@"; }
query() { psql -qAtX -v ON_ERROR_STOP=1 "$@"; }

record() { # action, file name
  query -d squidfeet -v action="$1" -v file="$2" <<'SQL'
INSERT INTO audit_event (action, detail) VALUES (:'action', jsonb_build_object('file', :'file'::text));
SQL
}

backup() {
  name="squidfeet-$(date -u +%Y%m%dT%H%M%SZ).dump"
  part="/backups/.$name.partial"
  trap 'rm -f "$part"' EXIT
  pg_dump -Fc -d squidfeet -f "$part"
  # Reads the whole archive, so a damaged file is found now and not on the day it is needed.
  pg_restore -f /dev/null "$part"
  chown "$(stat -c %u:%g /backups)" "$part"
  mv "$part" "/backups/$name"
  record backup.created "$name"
  echo "Backup written: $name"
}

restore() {
  name=${1:-}
  mode=${2:-}
  [ -n "$name" ] || fail "Usage: docker compose run --rm restore <file name> [--replace]"
  [ -z "$mode" ] || [ "$mode" = --replace ] || fail "Unknown option: $mode"
  file="/backups/$(basename "$name")"
  [ -f "$file" ] || fail "There is no file named $(basename "$name") in the backup folder."

  users=$(admin -c "SELECT count(*) FROM pg_stat_activity WHERE datname = 'squidfeet'")
  [ "$users" = 0 ] || fail "The database is in use. Run this first: docker compose stop app"
  tables=$(query -d squidfeet -c "SELECT count(*) FROM information_schema.tables WHERE table_schema NOT IN ('pg_catalog', 'information_schema')")
  if [ "$tables" != 0 ] && [ "$mode" != --replace ]; then
    fail "The database already holds data. Add --replace to swap it for the backup. The current data is kept as squidfeet_replaced."
  fi

  # The backup is restored beside the live database. A failure leaves the live one unchanged.
  admin -c "DROP DATABASE IF EXISTS squidfeet_incoming" -c "CREATE DATABASE squidfeet_incoming"
  pg_restore --exit-on-error --single-transaction --no-owner -d squidfeet_incoming "$file"
  # Sign-ins from the time of the backup must not become valid again.
  query -d squidfeet_incoming -c "DELETE FROM session" -c "DELETE FROM login_attempt"
  # The same holds for access keys that were deleted since. Backups from before version 4 of the schema have none.
  query -d squidfeet_incoming <<'SQL'
DO $$ BEGIN IF to_regclass('access_key') IS NOT NULL THEN DELETE FROM access_key; END IF; END $$;
SQL
  if [ "$tables" = 0 ]; then
    admin -c "DROP DATABASE squidfeet"
    admin -c "ALTER DATABASE squidfeet_incoming RENAME TO squidfeet"
  else
    admin -c "DROP DATABASE IF EXISTS squidfeet_replaced"
    admin <<'SQL'
BEGIN;
ALTER DATABASE squidfeet RENAME TO squidfeet_replaced;
ALTER DATABASE squidfeet_incoming RENAME TO squidfeet;
COMMIT;
SQL
  fi
  record backup.restored "$(basename "$name")"
  echo "Restored: $(basename "$name"). Start the app with: docker compose up -d"
}

command=$1
shift
case "$command" in
  backup | restore) "$command" "$@" ;;
  *) fail "Unknown command: $command" ;;
esac
