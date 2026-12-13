#!/usr/bin/env bash
# End-to-end check of the Docker stack, used by CI and runnable by hand:
# security headers, API health through nginx, non-root containers, and the
# backup/restore drill (docs/restore-drill.md) against the seeded demo data.
#
#   cp .env.example .env && docker compose up -d --build --wait && scripts/stack-smoke.sh
set -euo pipefail

base="http://localhost:${WEB_PORT:-3000}"
fail() { echo "FAIL: $*" >&2; exit 1; }
dbq() {
    docker compose exec -T db sh -c 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -tAc "$0"' "$1" | tr -d '[:space:]'
}
counts() {
    dbq "SELECT (SELECT count(*) FROM items)||'/'||(SELECT count(*) FROM item_links)||'/'||(SELECT count(*) FROM audit_logs)||'/'||(SELECT count(*) FROM attachments)"
}
# Fingerprint of every stored file's bytes, so the drill proves attachments survive intact
files_md5() {
    dbq "SELECT coalesce(md5(string_agg(md5(content), ',' ORDER BY id)), 'none') FROM attachment_blobs"
}

echo "== headers"
headers="$(curl -fsSI "$base/")"
for h in "Content-Security-Policy: default-src 'self'" "X-Content-Type-Options: nosniff" \
         "Referrer-Policy: strict-origin-when-cross-origin" "frame-ancestors 'none'"; do
    grep -qiF "$h" <<<"$headers" || fail "missing header: $h"
done
grep -qiE '^server: nginx/' <<<"$headers" && fail "nginx version is exposed"
grep -qiF "Permissions-Policy: camera=()" <<<"$headers" || fail "missing header: Permissions-Policy"
grep -qiF "Cache-Control: no-cache" <<<"$headers" || fail "index.html should not be cached"
asset="$(curl -fsS "$base/" | grep -oE '/assets/[^"]+\.js' | head -1)"
[ -n "$asset" ] || fail "no script asset in index.html"
asset_headers="$(curl -fsSI "$base$asset")"
grep -qiF "Cache-Control: max-age=31536000" <<<"$asset_headers" || fail "assets should be cached"
grep -qiF "Content-Security-Policy: default-src 'self'" <<<"$asset_headers" || fail "assets lost the security headers"

echo "== health and API through nginx"
curl -fsS "$base/api/health" | grep -q '"db":"ok"' || fail "health"
curl -fsS "$base/api/item-types" >/dev/null || fail "item-types"

echo "== Windchill (stand-in) connected and referenced by the demo parts"
curl -fsS "$base/api/windchill/status" | grep -q '"enabled":true' || fail "windchill status"
curl -fsS "$base/api/item-types/windchill-parts" >/dev/null || fail "windchill parts table"

echo "== only web is published"
# `docker compose port` prints ":0" (exit 0) for an exposed but unpublished port,
# so check the host side of each publisher instead.
for s in db api backup; do
    published="$(docker compose ps "$s" --format '{{range .Publishers}}{{if .PublishedPort}}{{.PublishedPort}} {{end}}{{end}}')"
    [ -z "${published// /}" ] || fail "$s publishes host port(s) $published"
done
web_ports="$(docker compose ps web --format '{{range .Publishers}}{{if .PublishedPort}}{{.PublishedPort}} {{end}}{{end}}')"
[ -n "${web_ports// /}" ] || fail "web is not published"

echo "== non-root"
for s in api web backup windchill-mock; do
    user="$(docker compose exec -T "$s" id -u | tr -d '[:space:]')"
    [ "$user" != 0 ] || fail "$s runs as root"
done

echo "== attachments: a 12 MB upload through nginx, served back byte for byte"
draft="$(dbq "SELECT i.id FROM items i JOIN item_types t ON t.id = i.item_type_id WHERE i.lifecycle_state = 'Draft' AND NOT t.is_external LIMIT 1")"
[ -n "$draft" ] || fail "no Draft record to attach to"
big="$(mktemp)"; got="$(mktemp)"
{ printf '%%PDF-1.4\n'; head -c 12000000 /dev/urandom; } > "$big"
att="$(curl -fsS -F "file=@$big;filename=smoke-report.pdf" "$base/api/items/$draft/attachments")" || fail "attachment upload"
att_id="$(sed -E 's/.*"id":"([^"]+)".*/\1/' <<<"$att")"
curl -fsS -D "$got.h" -o "$got" "$base/api/attachments/$att_id/content" || fail "attachment download"
cmp -s "$big" "$got" || fail "downloaded attachment differs from the upload"
grep -qiF "content-disposition: attachment" "$got.h" || fail "attachment not served as a download"
grep -qiF "x-content-type-options: nosniff" "$got.h" || fail "attachment without nosniff"
code="$(curl -s -o /dev/null -w '%{http_code}' -F "file=@$big;filename=page.html" "$base/api/items/$draft/attachments")"
[ "$code" = 422 ] || fail "an .html upload got $code, expected 422"
rm -f "$big" "$got" "$got.h"

echo "== backup and restore drill"
before="$(counts)"
files_before="$(files_md5)"
[ "$files_before" != none ] || fail "no attachment bytes to back up"
[ "${before%%/*}" -gt 0 ] || fail "no seeded items to back up"
docker compose run --rm -T backup now
dump="$(docker compose run --rm -T --entrypoint ls backup -1 /backups | tr -d '\r' | grep '^plm-' | tail -1)"
[ -n "$dump" ] || fail "no dump written"
# Lose data: delete two records that nothing links to, and every stored file.
dbq "DELETE FROM items WHERE id IN (SELECT id FROM items WHERE id NOT IN (SELECT target_item_id FROM item_links) LIMIT 2)" >/dev/null
dbq "DELETE FROM attachments; DELETE FROM attachment_blobs" >/dev/null
[ "$(counts)" != "$before" ] || fail "delete did not change counts"
if scripts/restore.sh "$dump"; then fail "restore into a non-empty database did not refuse"; fi
scripts/restore.sh "$dump" --force
after="$(counts)"
[ "$after" = "$before" ] || fail "counts after restore $after differ from before $before"
[ "$(files_md5)" = "$files_before" ] || fail "attachment bytes differ after restore"
echo "items/links/audit/attachments before $before, after restore $after (file bytes match)"
echo "OK"
