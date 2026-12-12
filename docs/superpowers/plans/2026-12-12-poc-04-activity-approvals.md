# Workstream C: Activity Log and Approvals Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One filterable log of every change, and a submit → approve/reject flow before records become official.

**Architecture:** `GET /api/activity` over `audit_logs` joined to items/types with keyset pagination. Lifecycle gains `InReview`; submit/approve/reject endpoints in `routes/items/lifecycle.rs`; approve reuses the release logic.

**Tech Stack:** Rust/Axum/sqlx, PostgreSQL 16, React 18, TanStack Query.

**Spec:** `docs/superpowers/specs/2026-12-12-poc-feature-set-design.md` (F7, F8). Read `2026-12-12-poc-00-overview.md` first. Starts after Workstream 0 is merged.

## Global Constraints
- Migration file: `backend/migrations/0005_activity_approvals.sql`.
- Lifecycle values: `Draft`, `InReview`, `Released`, `Obsolete` (UI label "In Review").
- New audit actions: `SUBMIT`, `APPROVE`, `REJECT` (D adds `IMPORT`).
- Submit refused with 409 while the record has suspect links. Approve by the submitter → 403 `FORBIDDEN` "You can't approve your own submission." Approve/reject by an Engineer → 403 "Only approvers can approve." Reject requires non-empty `comment` (422).
- If Approve hits the suspect check, return the existing 409; record stays `InReview`.
- `POST /release` requires `InReview` (409 otherwise). The UI no longer shows a Release button.
- Activity page size 50; cursor = base64 of `changed_at|id`.

## Review Focus
- Approve races a reject from another approver: only one wins; the second gets 409 "No longer in review". → Task 2 test `test_second_decision_returns_409`.
- Engineer edits a record while it's In Review → 409 with lock reason. → Task 2 test `test_patch_in_review_returns_409`.
- Activity filter by date range uses the person's day boundaries: API takes full ISO timestamps; the frontend converts local dates. → Task 3 step.
- Activity rows for deleted fields still render (field key shown raw). → Task 1 test `test_activity_survives_deleted_field`.
- Pagination stable when new entries arrive between pages (keyset, not offset). → Task 1 test `test_activity_cursor_stable_under_inserts`.

---

### Task 1: Activity endpoint

**Files:** Create `backend/src/routes/activity.rs`, migration 0005 (index `audit_logs (changed_at DESC, id DESC)`); Modify `backend/src/lib.rs`, `backend/src/models.rs`; Test `backend/tests/activity_tests.rs`.

**Interfaces:**
- Produces `GET /api/activity?type=<slug>&item_code=&user_id=&action=<A,B>&from=&to=&q=&cursor=&format=csv` → `{ entries: [ActivityEntry], next_cursor: string|null }`, where `ActivityEntry { id, changed_at, user_name, user_id, action, item_id, item_code, revision, type_slug, type_name, field_key, old_value, new_value, comment }`. `format=csv` streams all matching rows (no cursor) with header `time,user,action,table,record,revision,field,old,new,comment`.

- [ ] **Step 1: Failing tests:** `test_activity_lists_newest_first`, `test_activity_filters_combine` (type + user + action), `test_activity_text_search_matches_values`, `test_activity_cursor_stable_under_inserts`, `test_activity_csv_export_header`, `test_activity_survives_deleted_field`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement with one dynamic `QueryBuilder` query. **Step 4:** pass. Commit `feat: central activity endpoint with filters and CSV`.

### Task 2: Approval flow backend

**Files:** Modify migration 0005 (lifecycle check adds `InReview`; actions add `SUBMIT/APPROVE/REJECT`; `audit_logs.comment TEXT NULL`), `backend/src/routes/items/lifecycle.rs`, `crud.rs` (lock `InReview`), `backend/src/error.rs` (`Forbidden` → 403 `FORBIDDEN`), `backend/src/lib.rs`; Test `backend/tests/approval_tests.rs`; update existing release tests to submit first.

**Interfaces:**
- Produces `POST /api/items/{id}/submit {note?}` → hydrated item `InReview`; `POST /api/items/{id}/approve` → hydrated item `Released`; `POST /api/items/{id}/reject {comment}` → hydrated item `Draft`; `GET /api/approvals` → `[{ item: HydratedItem, type_slug, type_name, submitted_by, submitted_at, note }]` oldest first.
- Consumes `Actor` (Workstream 0); `isLocked` frontend helper.

- [ ] **Step 1: Failing tests:** `test_submit_approve_releases`, `test_reject_returns_to_draft_with_comment`, `test_reject_requires_comment`, `test_self_approval_forbidden`, `test_engineer_cannot_approve`, `test_submit_blocked_by_suspect_links`, `test_approve_blocked_by_new_suspect_stays_in_review`, `test_patch_in_review_returns_409`, `test_second_decision_returns_409`, `test_release_requires_in_review`, `test_approvals_inbox_lists_pending`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement; approve = lock row, check state, call existing release function. **Step 4:** full `cargo test` → pass. Commit `feat: submit, approve and reject`.

### Task 3: Activity page

**Files:** Create `frontend/src/routes/ActivityView.tsx`; Modify `frontend/src/App.tsx` (`/activity`), `Layout.tsx` (sidebar "Activity"), `frontend/src/api/{client,types}.ts`.

- [ ] **Step 1:** Filter bar: Table, User, Action (multi), date range (local dates → ISO bounds), search box; results table per spec sketch (time, user, action, record + revision, change "old → new"); infinite scroll via `next_cursor`; "Export CSV" downloads `format=csv` with the same filters. Row click → `/t/{slug}?item={item_id}` opening the inspector at that revision.
- [ ] **Step 2:** Inspector's existing audit tab gains "See all activity" linking to `/activity?item_code=…`.
- [ ] **Step 3:** `npm run build` → pass; screenshot with filters applied. Commit `feat: activity page`.

### Task 4: Approvals UI

**Files:** Create `frontend/src/routes/ApprovalsView.tsx`; Modify `App.tsx` (`/approvals`), `Layout.tsx` (sidebar "Approvals" with pending-count badge, shown to everyone, actions only for Approvers), `RecordInspectorSheet.tsx`, `frontend/src/lib/lifecycle.ts` (`isLocked` adds `InReview`), `TableView.tsx` (state badge colour for In Review).

- [ ] **Step 1:** Inspector: Draft → "Submit for approval" (optional note); In Review → banner "Waiting for approval since {time}" and, for approvers who didn't submit, Approve / Reject (comment dialog). Remove the Release button.
- [ ] **Step 2:** Approvals page: list with record, table, submitter, note, age; inline Approve/Reject; 403/409 messages shown as toasts verbatim.
- [ ] **Step 3:** `npm run build` → pass; screenshot as Sam (submit) then Priya (approve). Commit `feat: approvals inbox and inspector actions`.
