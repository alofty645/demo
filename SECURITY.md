# Security

This is a proof of concept. It runs without sign-in (demo mode) until IT registers it
in Microsoft Entra ID; then `AUTH_MODE=entra` turns on single sign-on
(`docs/entra-id-setup.md`). This page states what is protected in each mode. Report a problem to the repository owner.

## In place

**Sign-in (`AUTH_MODE=entra`)**
- Microsoft Entra ID single sign-on: authorization code flow with PKCE, no client secret.
- The API checks every request's access token (signature against Entra's signing keys,
  issuer, audience, expiry, tenant, `access_as_user` scope; RS256 only). Only
  `/api/health` and `/api/auth/config` are public. Missing or bad token: 401.
- Roles (Engineer, Approver) come from Entra app roles on every request; no PLM role: 403.
  The API enforces them (for example only approvers decide approvals or edit flows).
- The demo `X-Acting-As` header is ignored. Bad or missing Entra settings stop the API at
  startup instead of falling back to demo mode.
- Tokens live in the tab's session storage; sign-out also ends the Microsoft session.

**Secrets and network**
- Database credentials come from `.env` (git-ignored; template in `.env.example`).
  `docker compose up` refuses to start if they are missing, instead of running with
  empty passwords.
- Only the web container is published. The database and API are reachable only inside
  the Compose network (`docker-compose.dev.yml` publishes them on 127.0.0.1 for local
  development).

**Windchill connection (`WINDCHILL_URL`, off by default)**
- Read-only by design: the API sends only `GET` requests to Windchill REST Services, with a
  service account IT gives read access only (`docs/windchill-setup.md`). Windchill records
  copied into the app can't be edited, revised, imported over or have columns changed.
- The service account password lives in `.env` only. It is never logged, returned in an
  error or stored in the database; a URL with credentials in it is refused at startup.
- Typed numbers are checked against a strict pattern and quoted as OData strings, so they
  can't change a query. Redirects are not followed; TLS certificates are always checked.
- Every change a sync brings in is written with its audit row ("Windchill sync") and
  outbox event in one transaction, like any other change.
- The `windchill-mock` stand-in is for demos only: published on 127.0.0.1, it has demo
  buttons that change its data without sign-in. Remove `COMPOSE_PROFILES=windchill-mock`
  from `.env` when pointing at a real Windchill.

**Containers**
- Application containers run as non-root users: the API as `app` (uid 10001) on
  `debian:bookworm-slim`, the web server on `nginx-unprivileged`, backups as `postgres`.
  The official Postgres image starts as root and runs the database server as `postgres`.
- CI builds the images and checks headers, published ports and non-root users on every change.

**Web server (nginx)**
- `Content-Security-Policy: default-src 'self'; connect-src 'self' https://login.microsoftonline.com; img-src 'self' data: blob:; frame-src blob:; object-src blob:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'`
  (`blob:` only lets the app show attachment previews it fetched itself)
- `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin`,
  `X-Frame-Options: DENY`, `Permissions-Policy` (no camera, microphone, location, payment, USB); server version hidden; request bodies capped at 10 MB
  (26 MB on the attachment upload route).

**API**
- Request bodies limited to 1 MB (10 MB only for spreadsheet import); over the limit is 413.
- Spreadsheets are read cell by cell with limits on rows, columns and filled cells, so a
  small file that claims a huge sheet can't exhaust the API's memory; parsing runs off the
  request threads.
- Requests time out after 30 seconds (408).
- CORS allows only the app's own origin (`ALLOWED_ORIGIN`).
- Server errors return `"Internal server error"` and never SQL text or internals;
  details go to the server log. A crash in one request returns 500 and the API keeps serving.
- Every change is written in one database transaction with its audit log entry, so the
  audit trail cannot drift from the data. Released records cannot be edited.
- Edit conflict protection: a save based on stale data is refused (409) instead of
  silently overwriting someone else's change.

**File attachments**
- Accepted by an allow-list of types (PDF, PNG/JPEG/GIF/WebP, text/CSV, Excel, Word,
  PowerPoint, STEP), each checked against the file's real contents, so a renamed HTML or
  program is refused. HTML, SVG and scripts are never accepted. 25 MB per file, 100 per record.
- The server sets the stored type from the extension, never from the browser, and strips
  folders and control characters from file names.
- Downloads are always sent as `attachment` with `nosniff` and
  `Content-Security-Policy: default-src 'none'; sandbox`; previews are shown from a blob the
  app fetched with the user's sign-in, so a file can't run script in the app.
- Files are stored in the database, so backups and restores carry them; each upload and
  removal has its audit row in the same transaction. Released revisions' files can't change.
- Not yet: virus scanning. Add an antivirus check (e.g. ClamAV) before production use.

**Change control**
- CI on every pull request: formatting, `clippy -D warnings`, integration tests against
  Postgres, frontend lint and type check, and dependency scans (`cargo audit`,
  `npm audit --audit-level=high`). Accepted advisories are listed with reasons in
  `backend/.cargo/audit.toml`.

**Rate limits**
- Live Windchill calls (search, resolve, sync, pull preview) and spreadsheet uploads
  (preview, dry run, import) are limited per person: 60 and 30 a minute by default
  (`RATE_LIMIT_WINDCHILL_PER_MINUTE`, `RATE_LIMIT_IMPORTS_PER_MINUTE`, 0 = off). Past
  the limit: 429 `RATE_LIMITED` with `Retry-After`. Limits are kept in the API's memory
  (one API process), keyed by the signed-in or acting person.

**Demo data**
- The HX-200 demo is seeded only when `SEED_DEMO=true` (set in `.env.example`); without
  it a fresh database starts empty, so a first real deploy has no demo records.

**Backups**
- Daily `pg_dump` backups, 14 kept (configurable); restore refuses to overwrite a
  database that has data unless told to, and runs in one transaction so a bad dump
  changes nothing. See `docs/restore-drill.md`.

## Still to do

- Register the app in Entra and set `AUTH_MODE=entra` (IT, see `docs/entra-id-setup.md`).
  Until then the demo "acting as" picker is not authentication: anyone who can reach the
  app can act as any user.
- TLS termination at the company reverse proxy, with HSTS.
- Backups copied off the host (the `backups` volume lives on the same machine as the data).
- Per-user audit of reads, if required. In demo mode rate limits are per acting user, so
  they slow a runaway script but don't stop someone who switches identity.
- Windchill: a read-only service account from IT, and OAuth instead of basic auth if your
  Windchill requires it.
