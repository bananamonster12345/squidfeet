#!/bin/sh
# Runs inside the postgres image. See docs/backup.md.
set -eu
umask 077
cd /run/squidfeet-master
[ -t 0 ] && echo "Paste the master key and press Enter:" >&2
read -r key || true
key=$(printf %s "${key:-}" | tr -d ' \r\t')
if [ "${#key}" != 64 ] || printf %s "$key" | grep -q '[^0-9a-fA-F]'; then
  echo "This is not a master key. It has 64 characters from 0 to 9 and a to f. Nothing was changed." >&2
  exit 1
fi
printf %s "$key" > master-key.new
chmod 444 master-key.new
[ ! -s master-key ] || mv master-key "master-key.$(date -u +%Y%m%dT%H%M%SZ)"
mv master-key.new master-key
echo "Master key restored. If the app is running, restart it with: docker compose restart app"
