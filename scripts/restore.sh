#!/usr/bin/env bash
# Restore the PLM database from a pg_dump -Fc backup.
#
#   scripts/restore.sh <dump> [--force]
#
# <dump> is either a file on this machine or the name of a dump in the Compose
# `backups` volume (e.g. plm-20261212-020000.dump; list them with
#   docker compose run --rm --entrypoint ls backup -1 /backups ).
#
# Refuses to touch a database that already holds records unless --force is
# given. Then it replaces the whole public schema with the dump's contents and
# checks the API health endpoint. The replace runs in a single transaction, so a
# failed restore leaves the database as it was.
#
# Two ways to reach the database:
#   * Compose (default): runs pg tools inside the `db` container and stops the
#     api container while restoring. Run from the repository root.
#   * Direct: set PGHOST (plus PGPORT, PGUSER, PGPASSWORD, PGDATABASE) to use
#     local psql/pg_restore, e.g. for the restore drill without Docker.
#
# RESTORE_HEALTH_URL overrides the health check URL (default
# http://localhost:${WEB_PORT:-3000}/api/health); set it empty to skip the check.
set -euo pipefail

usage() { echo "usage: $0 <dump> [--force]" >&2; exit 2; }

dump=""
force=0
for arg in "$@"; do
    case "$arg" in
        --force) force=1 ;;
        -h|--help) usage ;;
        -*) echo "unknown option $arg" >&2; usage ;;
        *) [ -z "$dump" ] || usage; dump="$arg" ;;
    esac
done
[ -n "$dump" ] || usage

health_url="${RESTORE_HEALTH_URL-http://localhost:${WEB_PORT:-3000}/api/health}"

if [ -n "${PGHOST:-}" ]; then
    mode=direct
    db_name="${PGDATABASE:?set PGDATABASE}"
    run_psql() { psql -v ON_ERROR_STOP=1 -X -q "$@"; }
    to_sql() { pg_restore --no-owner -f -; }
    [ -f "$dump" ] || { echo "dump file not found: $dump" >&2; exit 1; }
    read_dump() { cat "$dump"; }
else
    mode=compose
    command -v docker >/dev/null || { echo "docker not found; set PGHOST to restore directly" >&2; exit 1; }
    # Database name and user as the db container sees them.
    db_name="$(docker compose exec -T db sh -c 'printf %s "$POSTGRES_DB"')"
    db_user="$(docker compose exec -T db sh -c 'printf %s "$POSTGRES_USER"')"
    run_psql() { docker compose exec -T db psql -U "$db_user" -d "$db_name" -v ON_ERROR_STOP=1 -X -q "$@"; }
    to_sql() { docker compose exec -T db pg_restore --no-owner -f -; }
    if [ -f "$dump" ]; then
        read_dump() { cat "$dump"; }
    else
        case "$dump" in */*) echo "dump file not found: $dump" >&2; exit 1 ;; esac
        docker compose run --rm -T --no-deps --entrypoint test backup -f "/backups/$dump" \
            || { echo "no dump named $dump in the backups volume" >&2; exit 1; }
        read_dump() { docker compose run --rm -T --no-deps --entrypoint cat backup "/backups/$dump"; }
    fi
fi

echo "Restoring $dump into database '$db_name' ($mode mode)"

has_items="$(run_psql -tA -c "SELECT to_regclass('public.items') IS NOT NULL")"
existing=0
if [ "${has_items//[[:space:]]/}" = t ]; then
    existing="$(run_psql -tA -c "SELECT count(*) FROM public.items")"
    existing="${existing//[[:space:]]/}"
fi
if [ "$existing" != "0" ] && [ "$force" -ne 1 ]; then
    echo "REFUSED: '$db_name' already holds $existing item rows. Re-run with --force to replace them." >&2
    exit 1
fi
[ "$existing" = "0" ] || echo "--force given: replacing $existing existing item rows"

if [ "$mode" = compose ]; then
    echo "Stopping api while restoring"
    docker compose stop api >/dev/null
fi

# Convert the whole dump to SQL before touching the database, so an unreadable
# or truncated dump is rejected while the current data is still in place.
sql_file="$(mktemp)"
trap 'rm -f "$sql_file"' EXIT
if ! read_dump | to_sql > "$sql_file"; then
    echo "Could not read $dump as a pg_dump archive; database left unchanged." >&2
    [ "$mode" = compose ] && docker compose start api >/dev/null
    exit 1
fi

# One transaction: drop every user schema, then replay the dump. If any
# statement fails, psql rolls back and the database is left exactly as it was.
{
    cat <<'SQL'
SET client_min_messages = warning;
DO $$
DECLARE s text;
BEGIN
    FOR s IN SELECT nspname FROM pg_namespace
             WHERE nspname NOT LIKE 'pg\_%' AND nspname <> 'information_schema'
    LOOP
        EXECUTE format('DROP SCHEMA %I CASCADE', s);
    END LOOP;
END $$;
CREATE SCHEMA public;
SQL
    cat "$sql_file"
} | run_psql --single-transaction -o /dev/null || {
    echo "Restore failed and was rolled back; database left unchanged." >&2
    [ "$mode" = compose ] && docker compose start api >/dev/null
    exit 1
}
restored="$(run_psql -tA -c "SELECT count(*) FROM public.items")"
echo "Restored. items rows: ${restored//[[:space:]]/}"

if [ "$mode" = compose ]; then
    echo "Starting api"
    docker compose start api >/dev/null
fi

if [ -n "$health_url" ]; then
    echo "Checking $health_url"
    for _ in $(seq 1 30); do
        if body="$(curl -fsS "$health_url" 2>/dev/null)"; then
            echo "Healthy: $body"
            exit 0
        fi
        sleep 2
    done
    echo "API did not report healthy at $health_url after restore" >&2
    exit 1
fi
