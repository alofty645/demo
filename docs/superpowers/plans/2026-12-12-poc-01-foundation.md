# Workstream 0: Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give every write a real (demo) user, refuse silent overwrites, show locked records, and split `items.rs` so the parallel workstreams don't collide.

**Architecture:** A `users` table plus an Axum extractor `Actor` resolved from the `X-Acting-As` header; all audit/created_by writes take the actor. PATCH carries `expected_updated_at` and returns 409 `EDIT_CONFLICT` on mismatch. Frontend gets a header picker and a lock indicator.

**Tech Stack:** Rust, Axum 0.8, sqlx (runtime queries), PostgreSQL 16, React 18, AG Grid Community 33, TanStack Query.

**Spec:** `docs/superpowers/specs/2026-12-12-poc-feature-set-design.md` (F1, F9 edit conflict and locked display). Read `2026-12-12-poc-00-overview.md` first.

## Global Constraints
- Migration file: `backend/migrations/0003_users_and_concurrency.sql` (number reserved).
- Picker banner copy, exactly: "Demo identity, sign-in comes later."
- Conflict error code, exactly: `EDIT_CONFLICT`, HTTP 409.
- Seeded users (fixed UUIDs so tests and the frontend can reference them):
  | id | name | title | role |
  |----|------|-------|------|
  | `00000000-0000-7000-8000-000000000001` | Sam Lee | Design Engineer | Engineer |
  | `00000000-0000-7000-8000-000000000002` | Priya Shah | Engineering Manager | Approver |
  | `00000000-0000-7000-8000-000000000003` | Alex Chen | Quality Lead | Approver |
  | `00000000-0000-7000-8000-000000000004` | Jordan Taylor | Manufacturing Engineer | Engineer |
- Missing `X-Acting-As` header resolves to Sam Lee (keeps scripts and old tests working); an unknown or malformed id is 400 `BAD_REQUEST`. (Claude's call, recorded in the spec's calls list on merge.)

## Review Focus
- Two browser tabs edit the same record: second save gets the conflict message, not a silent overwrite. → Task 3 test `test_patch_stale_updated_at_returns_409`.
- Header with a valid UUID that isn't a user → 400, not 500. → Task 2 test `test_unknown_actor_returns_400`.
- Grid cell edit after the record was released in another tab → UI shows the lock reason, not a generic error. → Task 4 manual check step.
- `updated_at` round-trip precision: Postgres microseconds vs JSON string must compare equal. → Task 3 test `test_patch_with_returned_updated_at_succeeds`.
- Revise/release also bump `updated_at`, so a stale form after release fails with 409 rather than editing. → covered by existing `test_patch_released_item_returns_409` plus Task 3.

---

### Task 1: Split `routes/items.rs` into modules (no behaviour change)

**Files:**
- Delete: `backend/src/routes/items.rs`
- Create: `backend/src/routes/items/mod.rs` (re-exports the public handlers), `crud.rs` (list/get/create/update), `lifecycle.rs` (release/revise/clear_suspect, `next_revision`), `hydrate.rs` (`hydrate_item`, `compute_lookups`, `get_item_label`, `build_search_text`, `fetch_hydrated`), `links.rs` (`create_link_internal`, `get_item_graph`), `audit.rs` (`insert_audit`, `insert_outbox`, `get_item_audit`).

**Interfaces:**
- Produces: identical public handler paths via `routes::items::*`; helpers become `pub(crate)`.

- [ ] **Step 1:** Move code verbatim into the modules; keep `lib.rs` routes unchanged.
- [ ] **Step 2:** Run `cargo clippy -- -D warnings && cargo test`. Expected: all 13 tests pass, unit test `revision_letters_increment` passes.
- [ ] **Step 3:** Commit `refactor: split items routes into modules`.

### Task 2: Users table and `Actor` extractor

**Files:**
- Create: `backend/migrations/0003_users_and_concurrency.sql`, `backend/src/actor.rs`, `backend/src/routes/users.rs`
- Modify: `backend/src/lib.rs`, `backend/src/routes/items/audit.rs`, every write handler in `routes/items/*.rs` and `routes/item_types.rs`
- Test: `backend/tests/actor_tests.rs`

**Interfaces:**
- Produces:
  - `pub enum Role { Engineer, Approver }` (serde as `"Engineer"`/`"Approver"`)
  - `pub struct Actor { pub id: Uuid, pub name: String, pub title: String, pub role: Role }` implementing `FromRequestParts<AppState>`
  - `insert_audit(tx, actor: &Actor, item_id, action, field_key, old_value, new_value, now)` — writes `changed_by = actor.name` and new column `changed_by_id = actor.id`
  - `GET /api/users` → `[{ id, name, title, role }]`
  - Migration: `users(id UUID PK, name TEXT, title TEXT, role TEXT CHECK IN ('Engineer','Approver'))` with the four seed rows; `audit_logs.changed_by_id UUID NULL REFERENCES users(id)`; `items.created_by_id UUID NULL REFERENCES users(id)`.

- [ ] **Step 1: Failing tests** in `actor_tests.rs`:
  - `test_write_records_acting_user`: create a table and item with header `X-Acting-As: …0002`; `GET /api/items/{id}/audit` → first entry `changed_by == "Priya Shah"`.
  - `test_missing_actor_defaults_to_sam`: same without header → `"Sam Lee"`.
  - `test_unknown_actor_returns_400`: header `X-Acting-As: 00000000-0000-7000-8000-0000000000ff` → 400, `error.code == "BAD_REQUEST"`.
  - `test_list_users`: `GET /api/users` → 4 entries, Priya's `role == "Approver"`.
- [ ] **Step 2:** `cargo test --test actor_tests` → FAIL (route missing).
- [ ] **Step 3:** Implement migration, `Actor` extractor (lookup by id in `users`), thread `&Actor` through all write handlers, add `/api/users`.
- [ ] **Step 4:** `cargo test` → all pass.
- [ ] **Step 5:** Commit `feat: demo users and acting-as identity on every write`.

### Task 3: Edit conflict protection

**Files:**
- Modify: `backend/src/models.rs` (`UpdateItem`), `backend/src/error.rs`, `backend/src/routes/items/crud.rs`, `backend/tests/graph_integrity_tests.rs` (existing PATCH calls send the field)
- Test: `backend/tests/concurrency_tests.rs`

**Interfaces:**
- Produces:
  - `UpdateItem.expected_updated_at: DateTime<Utc>` (required)
  - `AppError::EditConflict { current: HydratedItem, changed_by: String }` → 409, `code: "EDIT_CONFLICT"`, `details: { current, changed_by, changed_at }`
  - Hydrated items already expose `updated_at`; the frontend sends it back unchanged.

- [ ] **Step 1: Failing tests:**
  - `test_patch_with_returned_updated_at_succeeds`: create item, PATCH with its `updated_at` → 200.
  - `test_patch_stale_updated_at_returns_409`: PATCH once (200), PATCH again with the original `updated_at` → 409, `error.code == "EDIT_CONFLICT"`, `error.details.changed_by == "Sam Lee"`.
  - `test_patch_missing_expected_updated_at_returns_422`: → 422.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** In `update_item`, `SELECT … FOR UPDATE`, compare `updated_at` (truncate both to microseconds), raise `EditConflict` with the last audit entry's `changed_by`.
- [ ] **Step 4:** `cargo test` → all pass.
- [ ] **Step 5:** Commit `feat: refuse stale edits with EDIT_CONFLICT`.

### Task 4: Frontend picker, conflict handling, lock display

**Files:**
- Create: `frontend/src/lib/actor.ts`, `frontend/src/components/layout/ActingAsPicker.tsx`, `frontend/src/lib/lifecycle.ts`
- Modify: `frontend/src/api/client.ts`, `frontend/src/api/types.ts`, `frontend/src/components/layout/Layout.tsx`, `frontend/src/routes/TableView.tsx`, `frontend/src/components/dialogs/RecordInspectorSheet.tsx`

**Interfaces:**
- Produces:
  - `getActorId(): string` / `setActorId(id: string): void` (localStorage key `plm.actingAs`, default Sam's id); `client.ts` adds header `X-Acting-As` to every request.
  - `listUsers(): Promise<User[]>`; `type User = { id: string; name: string; title: string; role: 'Engineer' | 'Approver' }`
  - `isLocked(state: LifecycleState): boolean` in `lib/lifecycle.ts` — true for `Released`, `Obsolete` (C adds `InReview`).
  - `updateItem(id, data)` now requires `data.expected_updated_at`.

- [ ] **Step 1:** Header picker: "Acting as: {name}, {title}" dropdown with the banner copy beneath in muted text. Switching invalidates all queries.
- [ ] **Step 2:** Grid and inspector send `expected_updated_at`. On 409 `EDIT_CONFLICT`, toast "{changed_by} changed this {relative time}. Reload to see their changes." with a Reload action that refetches.
- [ ] **Step 3:** Grid: leading lock-icon column for `isLocked` rows; cells read-only; tooltip "Released records can't be edited. Create a new revision to change it." with the inspector's Revise button reachable.
- [ ] **Step 4:** `npm run build` → no type errors.
- [ ] **Step 5:** Against the running stack, screenshot: picker open; a locked row with tooltip; the conflict toast (two tabs). Expected: matches the copy above.
- [ ] **Step 6:** Commit `feat: acting-as picker, conflict toast, locked rows`.
