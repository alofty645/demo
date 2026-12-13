# Approve table and dashboard changes: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Changes to dashboards and to table design are made in a draft, reviewed through the approval flow, and published as one batch with a design audit trail.

**Architecture:**
- **Dashboards (PR A):**
  - Draft charts are ordinary `dashboard_charts` rows tagged with a `draft_id`. Each draft row keeps a `source_chart_id` pointing at the live chart it copies.
  - Every existing chart endpoint works on a draft when the request carries `?draft=<id>`, and is refused on live rows.
  - Publishing diffs the draft rows against live by `source_chart_id`.
- **Tables (PR B):**
  - A table draft holds the desired design as JSON (fields, format rules, owner, flow).
  - Publishing applies the diff through the existing internal functions.
- **Shared by both PRs:** `design_drafts`, the approval steps on the draft, `design_decisions`, `design_audit`, notifications, and My work.

**Tech Stack:** Rust/Axum/sqlx (runtime queries), Postgres 16, React + TanStack Query.

**Spec:** `docs/superpowers/specs/2026-12-13-design-change-approvals-design.md` (approach and its 5 calls approved by Aden, 2026-12-13).

## Global Constraints

- Invariant 3: a draft edit, a submit, a decision and a publish each happen in one transaction, with their outbox and audit rows.
- The author never decides their own draft. Submit is refused (409) if a step would have nobody but the author.
- At most one open draft (`draft` or `in_review`) per target.
  - A table and its own dashboard tab are separate targets.
  - A second person trying to open a draft gets 409 `DRAFT_OPEN`, with `details.author` naming who holds it.
- Live design writes without `?draft=` return 409 `DRAFT_REQUIRED`. These cover chart create/update/delete/order, field add/change/delete, format rules, table owner and table flow.
- New table and new shared dashboard creation stay direct. A brand-new shared dashboard's first charts also go through a draft. (Spec call 2 covers only the empty shell.)
- Windchill tables get no table drafts. Their dashboard tabs do get dashboard drafts.
- Migrations: next free number, 0023 for PR A and 0024 for PR B.
- CI gates: `cargo fmt --check`, `clippy --all-targets -D warnings`, tests, `npm run lint`, `format:check`, build and `npm test`.

## Review Focus

1. **Stale base.** Live was published by someone else after the draft opened, so publish returns 409, and the draft stays editable. Test: `publish_refuses_stale_base`.
2. **A chart's column is removed by a table publish while a dashboard draft uses it.** The draft still opens, and that chart shows `data.problem`. Publishing it is allowed, matching how live behaves today. Test: `draft_chart_with_removed_column_shows_problem`.
3. **Rejection.** The draft goes back to `draft` state for its author with the rejection comment. Live is untouched. Test: `reject_returns_draft_to_author`.
4. **Deleting a dashboard (or table) with an open draft.** The draft rows go with it (cascade). Notifications are cleared. Test: `delete_dashboard_removes_draft`.
5. **Reading live while a draft exists.** Reports, notes, shared dashboards and table tabs show only live rows. Test: `live_reads_ignore_draft_rows` (covers the dashboard GET, shared GET, report snapshot and note versions).

---

## PR A: dashboards

### Task 1: Schema and draft core

**Files:**
- Create: `backend/migrations/0023_design_drafts.sql`
- Create: `backend/src/design/mod.rs` (drafts, lookup, lock)
- Modify: `backend/src/lib.rs` (`pub mod design`)

**Interfaces:**
- **Tables:**
  - `design_drafts(id, target_kind 'table'|'table_dashboard'|'dashboard', item_type_id NULL FK cascade, dashboard_id NULL FK cascade, base_version INT, content JSONB NOT NULL DEFAULT '{}', state 'draft'|'in_review'|'published'|'discarded', steps JSONB NULL, current_step INT DEFAULT 0, note TEXT NULL, reject_comment TEXT NULL, created_by TEXT, created_by_id UUID, created_at, updated_at, submitted_at NULL, closed_at NULL)`, with a unique partial index on the target where `state IN ('draft','in_review')`.
  - `design_decisions(id, draft_id FK cascade, step, user_id, decision 'approve'|'reject', comment, decided_at)`.
  - `design_audit(id, draft_id, target_kind, item_type_id, dashboard_id, element, element_key, action 'add'|'change'|'remove', before JSONB, after JSONB, proposed_by, proposed_by_id, approved_by, approved_by_id, published_at)`.
  - `dashboard_charts` gets `draft_id UUID NULL REFERENCES design_drafts ON DELETE CASCADE` and `source_chart_id UUID NULL`.
  - `item_types` gets `design_version INT NOT NULL DEFAULT 0` and `dashboard_version INT NOT NULL DEFAULT 0`. `dashboards` gets `design_version`, `owner_user_id`, `owner_group_id` (with a `num_nonnulls <= 1` check).
  - New table `dashboard_approval_steps` with the same columns as `approval_steps`, but keyed by `dashboard_id`.
  - `notifications` gets `draft_id UUID NULL REFERENCES design_drafts ON DELETE CASCADE`.
  - The outbox `aggregate_type` check adds `'design_draft'`.
- **Produces:**
  - `pub enum Target { Table(Uuid), TableDashboard(Uuid), Dashboard(Uuid) }`
  - `pub struct Draft` (FromRow)
  - `pub async fn open_draft(tx, target, actor) -> AppResult<Draft>`: returns the actor's open draft in `draft` state, or creates one. For dashboard targets it copies the live charts as draft rows. It returns 409 `DRAFT_OPEN` if someone else holds one, and 409 `DRAFT_IN_REVIEW` if the actor's draft is in review.
  - `pub async fn editable_draft(tx, draft_id, target, actor) -> AppResult<Draft>`: locks the draft and checks it belongs to the target and the actor and is in `draft` state.
  - `pub async fn current_version(tx, target) -> AppResult<i32>`

- [ ] Write a test in `backend/tests/design_draft_tests.rs::opening_copies_live_charts`: open a table-dashboard draft for "parts"; the draft has the same number of charts, each with `source_chart_id` = a live id. A second open by another user returns 409 `DRAFT_OPEN`.
- [ ] Run it and see it fail. Implement the migration and `design/mod.rs`. Run it and see it pass.
- [ ] Commit.

### Task 2: Chart endpoints work on drafts; live reads ignore draft rows

**Files:**
- Modify: `routes/dashboards/mod.rs` and `shared.rs`.
- Modify: `notes.rs`, so that a note version is recorded at publish rather than on each draft edit.
- Modify: `reports.rs`, if it reads charts.

**Interfaces:**
- All chart writes take `Query(DraftParam { draft: Option<Uuid> })`.
  - Without a draft, they return 409 `DRAFT_REQUIRED`.
  - With a draft, they call `editable_draft` and filter `draft_id = $draft`.
- Live reads add `AND draft_id IS NULL`.
- `GET /api/item-types/{slug}/dashboard?draft=` and `GET /api/dashboards/{id}?draft=` return the draft's charts with data. The response also carries `draft: { id, state, author, changes: n }`.
- `POST /api/item-types/{slug}/dashboard/draft` and `POST /api/dashboards/{id}/draft` call `open_draft` and return the draft summary.
- `PATCH /api/dashboards/{id}?draft=` (name and description) writes to `content`.
- **Tests:**
  - `chart_writes_need_a_draft`
  - `draft_edits_dont_touch_live`
  - `live_reads_ignore_draft_rows`
- [ ] Write the tests and see them fail. Implement. Run the full `dashboard*` and `note_tests` suites. Commit.

### Task 3: Submit, decide, publish, discard, audit

**Files:**
- Create: `backend/src/design/review.rs`
- Create: `backend/src/routes/design.rs`
- Modify: `lib.rs` routes

**Interfaces:**
- `POST /api/design-drafts/{id}/submit` `{ note? }`:
  - Copies the target's flow into `steps`. That is the table's flow for `table_dashboard`, and `dashboard_approval_steps` (default: any Approver) for `dashboard`.
  - Sets the state to `in_review` and notifies the step's deciders with `approval_waiting` and `draft_id`.
  - Refused with 409 when there are no changes or no deciders.
- `POST /api/design-drafts/{id}/approve` `{ comment? }` and `/reject` `{ comment }`:
  - These use `approvals::step_deciders`, `step_complete` and the same 403 rules as records.
  - The last approval publishes.
  - Reject sets the state back to `draft` with `reject_comment`.
- `POST /api/design-drafts/{id}/discard`: the author only, while in `draft` state.
- `GET /api/design-drafts/{id}` → `{ draft, target: { kind, slug?, dashboard_id?, name }, steps, decisions, can_decide, decide_blocker, changes: [{ element, key, name, action, before, after }] }`
- `GET /api/design-drafts?mine=1|waiting=1` lists drafts for the banner and My work.
- `pub async fn publish(tx, draft, approver) -> AppResult<()>`:
  1. Checks the base version (409 on a stale base).
  2. Applies the draft rows to live by `source_chart_id`: update, insert or delete, then positions. Also applies name and description.
  3. Records note versions.
  4. Writes one `design_audit` row per change.
  5. Bumps the version, sets the state to `published` and deletes the draft rows.
  6. Writes the outbox event `DESIGN_PUBLISHED`.
- `pub async fn dashboard_changes(conn, draft) -> AppResult<Vec<Change>>`: the diff used by both review and publish.
- **Tests:**
  - `submit_approve_publishes`: Sam edits a chart title and adds a note, then submits; Priya approves; live has both changes, and `design_audit` holds 2 rows naming Sam and Priya.
  - `author_cannot_approve`
  - `reject_returns_draft_to_author`
  - `publish_refuses_stale_base`
  - `delete_dashboard_removes_draft`
- [ ] Write the tests and see them fail. Implement. Run them and see them pass. Commit.

### Task 4: Shared dashboard owner and flow; My work and notifications

**Files:**
- Modify: `routes/dashboards/shared.rs` (owner, flow GET/PUT; PUT on flow and owner goes through the draft's `content` for an existing dashboard, per spec call 3)
- Modify: `routes/my_work.rs`, `routes/notifications.rs`

**Interfaces:**
- `GET|PUT /api/dashboards/{id}/approval-flow?draft=` uses the same body as the table flow. On publish it is written to `dashboard_approval_steps`.
- `GET|PUT /api/dashboards/{id}/owner?draft=`
- My work gets `counts.design_waiting` and `design_waiting: [{ draft_id, target_kind, target_name, slug?, dashboard_id?, submitted_by, submitted_at, step_name, changes }]`, covering drafts where the actor can decide.
- Notifications return `draft_id`.
- **Tests:**
  - `shared_dashboard_flow_decides`
  - `my_work_lists_design_reviews`
- [ ] Write the tests and see them fail. Implement. Run them and see them pass. Commit.

### Task 5: Frontend for dashboards

**Files:**
- Create: `frontend/src/components/design/DraftBanner.tsx`, `DesignReviewView.tsx` (route `/design-reviews/{id}`)
- Modify:
  - `api/types.ts` and `client.ts`: every chart call takes an optional `draft`.
  - `DashboardView.tsx`, `SharedDashboardView.tsx`, `ChartDialog.tsx`, `NoteDialog.tsx`
  - `MyWorkView.tsx`
  - The notification bell, so that `draft_id` links to the review page.
  - `lib/activity.ts`, if design audit is shown.
- **Behaviour:**
  - "Edit dashboard" opens or resumes the person's draft (`?draft=` in the page URL).
  - While a draft is open, every add, edit, remove or move goes to it.
  - The banner shows "Draft: N changes · Submit for approval · Discard", or "In review, waiting on X", or "Rejected by X: comment".
  - Others see "Y is editing a draft" with no draft content.
  - The review page shows the change list, with before and after previews for charts and notes, plus Approve and Reject.
- [ ] Run `npm run lint`, `format:check` and `build`, and take Playwright screenshots (edit, submit, Priya approves, live updated). Commit.

### Task 6: Docs, seed, PR A

- [ ] Update CLAUDE.md: the API section "Design drafts and approvals", a decision row, migration 0023 and the layout.
- [ ] Seed: give the HX-200 shared dashboard owner Priya and a one-step flow (Priya). Leave one open draft by Sam ("Add supplier chart") in review, so the demo has something to approve.
- [ ] Update the demo-script note.
- [ ] Run the full backend suite and frontend checks. Open the PR, merge it on green, and update memory.

---

## PR B: tables

### Task 7: Table draft content and edits

**Files:**
- Create: `backend/src/design/table.rs`
- Modify: `routes/item_types.rs`, `format_rules.rs`, `owners.rs` (table owner), `approval_flows.rs`, `windchill.rs` (windchill-columns)

**Interfaces:**
- A table draft's `content` is `{ fields: [{ id?: live id, key, name, data_type, config, is_required, display_order }], format_rules: [...], owner: OwnerRef|null, flow: [FlowStep] }`. It is copied from live on open.
- The field add/change/delete, format rules PUT, owner PUT, flow PUT and windchill-columns endpoints take `?draft=`. They validate with the same functions against the draft's fields, plus the live records for violations, and edit `content`. Without a draft they return 409 `DRAFT_REQUIRED`.
- `GET /api/item-types/{slug}?draft=` returns the type with the draft's fields, for the column dialogs.
- `pub async fn table_changes(conn, draft) -> Vec<Change>`
- **Tests:**
  - `field_add_goes_to_draft`
  - `draft_delete_of_used_field_refused_at_publish`
  - `format_rules_in_draft`
- [ ] Write the tests and see them fail. Implement. Run them and see them pass. Commit.

### Task 8: Publish table drafts

- `publish` for `table` applies field changes in display order through `create_field_internal`, the update logic and the delete logic, all taking the transaction. Refactor those into tx-taking functions where they take the pool today. It then replaces the format rules, owner and flow, and writes the audit rows. The audit replaces today's person-less outbox-only trail for those.
- **Tests:**
  - `table_publish_applies_all`
  - `table_flow_change_approved_by_current_flow`
- [ ] Write the tests and see them fail. Implement. Run them and see them pass. Commit.

### Task 9: Frontend for tables, docs, PR B

- **Table view:**
  - An "Edit table design" button opens a draft.
  - The add-column, column-rules, formatting, owner and flow dialogs write to it.
  - A Draft panel lists the changes, with a banner like the dashboards'.
  - The grid stays live.
- **Review page:** handles table changes, with before and after for each column's config.
- **Activity:** a "Design changes" filter reads `GET /api/design-audit?item_type=&dashboard=`.
- [ ] Update CLAUDE.md, run screenshots and checks, open the PR, merge it on green, and update memory.
