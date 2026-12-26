# Backup and restore

## Back up

```sh
docker compose run --rm backup
```

This writes `backups/squidfeet-<UTC time>.dump`. The command reads the finished file back completely before it reports success. The Overview page warns when the last backup is older than 7 days.

A backup holds everything in the database, including your password hash. Store it like a private document, and keep a copy on another device. A backup on the same disk does not protect you from a disk failure.

There is no automatic schedule yet. Until the scheduler arrives in Phase 2, use your system's own, such as cron or Windows Task Scheduler.

## Restore on a new computer

Put the file in `backups/`, then run this before the first start:

```sh
docker compose run --rm restore squidfeet-20261223T120000Z.dump
docker compose up -d --build --wait
```

## Replace existing data

```sh
docker compose stop app
docker compose run --rm restore squidfeet-20261223T120000Z.dump --replace
docker compose up -d
```

- The backup is loaded into a separate database first, and the two are swapped only if that succeeds. A damaged file changes nothing.
- The replaced data stays in the same PostgreSQL server as `squidfeet_replaced` until the next `--replace`.
- All sessions end. Sign in with the password from the time of the backup.
- Access keys of AI apps are removed, because the backup may hold one that you deleted later. Create new ones under Settings.
