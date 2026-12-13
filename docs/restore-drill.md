# Backup and restore drill

Proves that a backup can bring back deleted data. Run it before a demo or after changing
the schema. Takes about two minutes.

## How backups work

- The `backup` service runs `pg_dump -Fc` every day at `BACKUP_SCHEDULE` (default `02:00`,
  container time `TZ`, default UTC) into the `backups` volume as
  `plm-YYYYmmdd-HHMMSS.dump`, keeping the newest `BACKUP_KEEP` (default 14).
- File attachments are stored in the database, so every dump includes them and a restore
  brings them back with their records. Expect dumps to grow with the files people attach.
- A dump is written under a temporary name and renamed only when complete, so a failed
  run never replaces a good backup.
- `scripts/restore.sh <dump> [--force]` refuses if the database already has records unless
  `--force` is given. It reads the whole dump before touching the database, then replaces
  everything in one transaction, so an unreadable dump or a failed restore leaves the data
  as it was. It stops the API while restoring and checks `/api/health` afterwards.

## Drill with Docker Compose

From the repository root, with the stack running (`docker compose up -d`):

```bash
# 1. Count what is there now
docker compose exec -T db sh -c 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -tAc \
  "SELECT (SELECT count(*) FROM items)||'"' items, '"'||(SELECT count(*) FROM item_links)||'"' links'"'"'"

# 2. Take a backup now and note its name
docker compose run --rm backup now
docker compose run --rm --entrypoint ls backup -1 /backups

# 3. Lose data: delete every record in one table
docker compose exec -T db sh -c 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -c \
  "DELETE FROM items WHERE item_type_id = (SELECT id FROM item_types WHERE slug = '"'hazard-register'"')"'

# 4. Restore. Without --force it refuses because the database still has records.
scripts/restore.sh plm-YYYYmmdd-HHMMSS.dump
scripts/restore.sh plm-YYYYmmdd-HHMMSS.dump --force

# 5. Count again: must match step 1, and the table shows its rows again in the app
```

The whole drill is scripted in `scripts/stack-smoke.sh`, which CI runs on every change.

## Drill without Docker

The same scripts work against any Postgres 16 when `PGHOST` is set:

```bash
export PGHOST=localhost PGUSER=plm PGPASSWORD=plm PGDATABASE=plm
BACKUP_DIR=/tmp/drill ops/backup/backup.sh now
psql -c "DELETE FROM items WHERE item_type_id = (SELECT id FROM item_types WHERE slug='hazard-register')"
RESTORE_HEALTH_URL=http://localhost:8080/api/health scripts/restore.sh /tmp/drill/plm-*.dump --force
```

## Last run

2026-12-12, Postgres 16, demo seed data:

| Step | Direct mode (real API) | Compose mode |
|------|------------------------|--------------|
| Before | 7 items, 4 links, 11 audit rows | 7 items |
| After deleting the Hazard Register rows | 3 items, 0 links, 3 audit rows | 3 items |
| Restore without `--force` | refused, exit 1 | refused, exit 1 |
| Restore with `--force` | 7 items, 4 links, 11 audit rows; health OK | 7 items; health OK |
| Truncated or non-dump file | rejected, 7 items untouched | |

CI repeats the Compose drill on every pull request (`scripts/stack-smoke.sh`, job
"Docker stack") and fails if counts after restore differ from before.
