# PLM POC Build: Workstream Overview

**Spec:** `docs/superpowers/specs/2026-12-12-poc-feature-set-design.md`

The spec is split into five plans, one per workstream, so each can run in its own
thread and branch. Read the spec and this overview before starting any of them.

| Plan | Workstream | Spec features | Depends on |
|------|-----------|---------------|------------|
| `2026-12-12-poc-01-foundation.md` | 0. Foundation | F1 identity, F9 edit conflict + lock display, `items.rs` split | nothing |
| `2026-12-12-poc-02-ops-hardening.md` | A. CI, hardening, backups | F9 CI + backup/restore, F10 | 0 merged (CI must run 0's tests) |
| `2026-12-12-poc-03-data-model.md` | B. Rules, IDs, one-to-many links, picker | F2, F3, identity setting from F4 | 0 merged |
| `2026-12-12-poc-04-activity-approvals.md` | C. Activity log, approvals | F7, F8 | 0 merged |
| `2026-12-12-poc-05-import-quality-demo.md` | D. Import, dashboard, editing, demo | F4, F5, F6, F11 | 0 and B merged; C merged before its demo-script task |

Order: **0 → (A ∥ B ∥ C) → D.** Nice-to-haves (spec section 6) are not planned.

## Shared rules for every workstream

- Branch per workstream from latest `main`; one PR per workstream; ask Aden before
  opening a PR or pushing to `main` (Aden's standing preference).
- CLAUDE.md invariants hold: no dynamic DDL, links only in `item_links`, every write does
  data + `audit_logs` + `outbox_events` in one transaction, Released (and, from C,
  In Review) records are not editable.
- **Migration numbers are reserved** so parallel branches don't collide:
  0 → `0003`, B → `0004`, C → `0005`, D → `0006`. A adds no migration.
- Backend tests: `cd backend && DATABASE_URL=postgres://plm:plm@localhost:5432/plm cargo test`
  (cloud containers have no Docker: start local Postgres 16 with
  `pg_ctlcluster 16 main start` and create role/db `plm`/`plm`). Every new endpoint or rule
  gets an integration test in `backend/tests/` using the existing `send()` helper.
- Frontend has no unit test runner; frontend tasks verify with `npm run build` (type check)
  and a Playwright screenshot of the changed screen against the running stack.
- New audit actions are added by the workstream that introduces them, by replacing the
  `audit_logs_action_check` constraint in its own migration with the full list so far.

## Files touched by more than one workstream

| File | Touched by | How collisions are avoided |
|------|-----------|-----------------------------|
| `backend/src/routes/items.rs` | 0, B, C, D | 0 splits it into `routes/items/{crud,lifecycle,hydrate,links,audit}.rs`; B owns `hydrate.rs` + `links.rs`, C owns `lifecycle.rs`, D adds new `import.rs` |
| `backend/src/lib.rs` (router) | 0, B, C, D | each adds route lines only; trivial merges |
| `backend/src/models.rs` | 0, B, C | each adds new structs at the end of its own section |
| `backend/src/schema_validator.rs` | B, D | D only calls B's functions |
| `backend/src/seed.rs` | 0, D | 0 adds nothing; D rewrites demo data |
| `frontend/src/components/layout/Layout.tsx` | 0, C, D | 0 adds the header picker; C and D each add one sidebar link |
| `frontend/src/routes/TableView.tsx` | 0, B, D | 0 adds lock column, B the link-cell editor, D paste + export toolbar |
| `frontend/src/api/{client,types}.ts` | all | append-only additions |
| `docker-compose.yml` | A only | |
