#!/bin/sh
# Database backups with retention.
#
#   backup.sh now        take one backup and prune, then exit
#   backup.sh schedule   take a backup every day at $BACKUP_SCHEDULE (default)
#
# Connection comes from the standard PG* variables (PGHOST, PGUSER, PGPASSWORD,
# PGDATABASE). Dumps are custom format (pg_dump -Fc), restorable with
# scripts/restore.sh.
#
#   BACKUP_DIR       where dumps go               (default /backups)
#   BACKUP_SCHEDULE  daily time HH:MM, container TZ (default 02:00)
#   BACKUP_KEEP      number of newest dumps kept   (default 14)
set -eu

BACKUP_DIR="${BACKUP_DIR:-/backups}"
BACKUP_SCHEDULE="${BACKUP_SCHEDULE:-02:00}"
BACKUP_KEEP="${BACKUP_KEEP:-14}"

log() { echo "[backup] $(date '+%Y-%m-%d %H:%M:%S %Z') $*"; }

case "$BACKUP_KEEP" in
    ''|*[!0-9]*|0) echo "BACKUP_KEEP must be a whole number of 1 or more" >&2; exit 2 ;;
esac
case "$BACKUP_SCHEDULE" in
    [0-2][0-9]:[0-5][0-9]) ;;
    *) echo "BACKUP_SCHEDULE must be a daily time HH:MM, got '$BACKUP_SCHEDULE'" >&2; exit 2 ;;
esac

backup_once() {
    mkdir -p "$BACKUP_DIR"
    name="plm-$(date '+%Y%m%d-%H%M%S').dump"
    tmp="$BACKUP_DIR/.$name.partial"
    # Write to a temporary name so a failed dump never looks like a good backup
    # and never pushes a good one out of the retention window.
    if pg_dump -Fc --no-owner --file "$tmp"; then
        mv "$tmp" "$BACKUP_DIR/$name"
        log "wrote $BACKUP_DIR/$name ($(wc -c < "$BACKUP_DIR/$name") bytes)"
    else
        rm -f "$tmp"
        log "pg_dump FAILED"
        return 1
    fi
    prune
}

prune() {
    # Names sort by time, newest first; keep the first $BACKUP_KEEP.
    ls -1 "$BACKUP_DIR" | grep -E '^plm-[0-9]{8}-[0-9]{6}\.dump$' | sort -r \
        | tail -n "+$((BACKUP_KEEP + 1))" | while read -r old; do
            rm -f "$BACKUP_DIR/$old"
            log "pruned $old"
        done
}

seconds_until_next_run() {
    now=$(date +%s)
    target=$(date -d "$(date +%Y-%m-%d) $BACKUP_SCHEDULE" +%s)
    if [ "$target" -le "$now" ]; then
        target=$((target + 86400))
    fi
    echo $((target - now))
}

case "${1:-schedule}" in
    now)
        backup_once
        ;;
    schedule)
        log "daily backups at $BACKUP_SCHEDULE, keeping $BACKUP_KEEP, into $BACKUP_DIR"
        while true; do
            wait_s=$(seconds_until_next_run)
            log "next backup in ${wait_s}s"
            sleep "$wait_s"
            # A failed run is logged and retried at the next scheduled time.
            backup_once || true
        done
        ;;
    *)
        echo "usage: backup.sh [now|schedule]" >&2
        exit 2
        ;;
esac
