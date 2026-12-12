# Workstream A: CI, Hardening, Backups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every change is tested automatically, the stack is hardened to a defensible POC standard, and backups are proven by a restore drill.

**Architecture:** GitHub Actions in `alofty645/demo`; secrets from `.env`; tower-http layers for limits/CORS/timeouts; nginx security headers; a `backup` Compose service running `pg_dump` on a schedule.

**Tech Stack:** GitHub Actions, Docker Compose, tower-http, nginx, PostgreSQL 16 tools.

**Spec:** `docs/superpowers/specs/2026-12-12-poc-feature-set-design.md` (F9 backup + CI, F10). Read `2026-12-12-poc-00-overview.md` first. Starts after Workstream 0 is merged.

## Global Constraints
- No migration in this workstream.
- CI fails on: `cargo fmt --check`, `cargo clippy -- -D warnings`, any test failure, `npm run build`, `npm run lint`, `cargo audit` findings, `npm audit --audit-level=high`.
- Default request body limit 1 MB; the import route (added by D at `/api/item-types/{slug}/import`) gets 10 MB. A exposes `pub const IMPORT_BODY_LIMIT: usize = 10 * 1024 * 1024;` in `lib.rs` for D to use.
- Backups: daily at 02:00 container time, keep 14 (both overridable by env `BACKUP_SCHEDULE`, `BACKUP_KEEP`) — builder's numbers, per spec section 9.
- Containers run as non-root.

## Review Focus
- A 500 caused by a SQL error returns `"Internal server error"` with no SQL text. → Task 2 test `test_internal_error_hides_details`.
- Request body over 1 MB → 413, not a hang or 500. → Task 2 test `test_oversized_body_returns_413`.
- Restore into a DB that already has data: script must refuse unless `--force`, to avoid clobbering live data by accident. → Task 4 step.
- `.env` missing: `docker compose up` fails fast with a clear message rather than starting with empty passwords. → Task 3 (`${POSTGRES_PASSWORD:?set in .env}`).
- CI Postgres service and test `DATABASE_URL` match the port used in the workflow. → Task 1 run.

---

### Task 1: CI workflow

**Files:** Create `.github/workflows/ci.yml`; Modify `README.md` (create if missing) with a status badge.

- [ ] **Step 1:** Workflow on `push` and `pull_request`: job `backend` (service `postgres:16-alpine` with `plm/plm/plm`, `DATABASE_URL=postgres://plm:plm@localhost:5432/plm`; steps fmt, clippy, test, `cargo install cargo-audit --locked && cargo audit`), job `frontend` (node 22: `npm ci`, `npm run lint`, `npm run build`, `npm audit --audit-level=high`). Cache cargo and npm.
- [ ] **Step 2:** Push the branch; check the run via `gh api repos/alofty645/demo/actions/runs?branch=<branch>`. Expected: both jobs green. Fix any existing lint/audit failures in the same task.
- [ ] **Step 3:** Commit `ci: test, lint and audit on every change`.

### Task 2: API hardening layers

**Files:** Modify `backend/src/lib.rs`, `backend/src/error.rs`, `backend/src/main.rs`; Test `backend/tests/hardening_tests.rs`.

**Interfaces:** Produces `IMPORT_BODY_LIMIT` (above); `build_router(pool)` signature unchanged; CORS origin from env `ALLOWED_ORIGIN` (default `http://localhost:3000`).

- [ ] **Step 1: Failing tests:**
  - `test_oversized_body_returns_413`: POST 1.5 MB JSON to `/api/item-types` → 413.
  - `test_internal_error_hides_details`: trigger `AppError::Database` (e.g. via a handler unit test or a forced error) → body `error.message == "Internal server error"`, no `"SQL"`/`"relation"` substring.
  - `test_cors_rejects_other_origin`: preflight from `http://evil.example` → no `access-control-allow-origin` header.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Add `DefaultBodyLimit::max(1 MB)`, `TimeoutLayer` 30 s, `CorsLayer` with the single origin; log full error server-side, return generic message for `Internal`/`Database`.
- [ ] **Step 4:** `cargo test` → pass. Commit `feat: body limits, timeouts, CORS, no leaked internals`.

### Task 3: Secrets, network, containers, headers

**Files:** Modify `docker-compose.yml`, `backend/Dockerfile`, `frontend/Dockerfile`, `frontend/nginx.conf`, `.gitignore`; Create `.env.example`, `SECURITY.md`; Modify `CLAUDE.md` commands section (`cp .env.example .env`).

- [ ] **Step 1:** Compose reads `POSTGRES_PASSWORD` etc. from `.env` with `:?` guards; remove `ports:` from `db` and `api` (only `web` published); `.env` in `.gitignore`.
- [ ] **Step 2:** Dockerfiles: create and `USER` a non-root user; nginx image uses `nginxinc/nginx-unprivileged` (listen 8080, map host 3000→8080).
- [ ] **Step 3:** nginx headers: `Content-Security-Policy "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'"`, `X-Content-Type-Options nosniff`, `Referrer-Policy strict-origin-when-cross-origin`; `server_tokens off`; `client_max_body_size 10m`.
- [ ] **Step 4:** `SECURITY.md`: one page, "In place" (list of the above + CI scans + audit log + edit-conflict protection) and "Comes with real sign-in" (SSO, enforced roles, TLS termination at the company proxy).
- [ ] **Step 5:** `docker compose config` validates (or, without Docker, `docker compose` lint skipped and noted); `curl -sI localhost:3000` on a Docker host shows the headers. Commit `feat: secrets out of repo, non-root containers, security headers`.

### Task 4: Backup and restore drill

**Files:** Create `ops/backup/Dockerfile`, `ops/backup/backup.sh`, `scripts/restore.sh`, `docs/restore-drill.md`; Modify `docker-compose.yml` (service `backup`, volume `backups`).

- [ ] **Step 1:** `backup.sh`: `pg_dump -Fc` to `/backups/plm-YYYYmmdd-HHMMSS.dump`, then delete all but newest `$BACKUP_KEEP`; loop driven by `BACKUP_SCHEDULE` via `crond`. Also runnable once: `docker compose run --rm backup now`.
- [ ] **Step 2:** `scripts/restore.sh <dump> [--force]`: refuses if target DB has rows in `items` unless `--force`; drops and recreates schema, `pg_restore`, then curls `/api/health`.
- [ ] **Step 3:** Drill, documented in `docs/restore-drill.md` with the exact commands: take a backup, delete a table's items via SQL, restore, confirm counts match. Run it locally with Postgres (no Docker needed: call the scripts with `PGHOST=localhost`). Expected: item count identical before delete and after restore.
- [ ] **Step 4:** Commit `feat: scheduled backups and tested restore`.
