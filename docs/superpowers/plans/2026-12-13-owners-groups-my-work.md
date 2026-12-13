# Owners, groups and "My work" Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Groups, table/record owners, group approval steps and a "My work" landing page (PR 1 of the spec).

**Architecture:** Migration 0021 adds `groups`/`group_members` and owner columns on `item_types` and `items`. A new `owners.rs` module resolves effective owners and owned-record sets; new routes `groups.rs`, `owners.rs` (set owner) and `my_work.rs`. Approval deciders expand groups in `approvals::step_deciders`. Frontend adds Groups and My work pages, an Owner grid column, and group pickers.

**Tech Stack:** Rust (Axum 0.8, sqlx runtime queries), PostgreSQL 16, React + AG Grid Community, Prettier.

**Spec:** `docs/superpowers/specs/2026-12-13-owners-my-work-commentary-design.md`

## Global Constraints

- No dynamic DDL; every write does data + audit (records) + outbox in one transaction.
- Owner = one user **or** one group (`CHECK` at most one set). Effective owner = record, else table, else revision creator.
- Owner changes allowed in any lifecycle state, never bump `items.updated_at`, copied on revise; refused (409 `RECORD_LOCKED`) for records of external (Windchill) tables.
- Group name 1-60 chars, unique case-insensitive; delete 409 while used (table owner, record owner, approval step).
- Group changes: outbox `GROUP_CHANGED`, no audit row. Record owner change: one `SET_OWNER` audit row per record + outbox `OWNER_CHANGED`. Table owner: outbox `TABLE_OWNER_CHANGED`.
- Deciders = named users + current group members, else every Approver; submitter excluded; `all` needs 2+ deciders after expansion.
- Suspect notifications go to the effective owner (all members for a group).
- CI gates: `cargo fmt --check`, `clippy --all-targets -D warnings`, tests, `npm run lint`, `npm run build`, `npm run format:check`.

## Review Focus

- Group deleted/emptied while it is a step's only decider: submit must 409 ("nobody can approve"), not hang.
- Record owner set to a group the acting user belongs to: shows in My work.
- Revise keeps a record-level owner override.
- Setting owner on a Released record succeeds and leaves `updated_at` unchanged (no edit conflict in an open grid).
- Bulk set owner with one id from another table: 422, nothing written.

---

### Task 1: Migration and model columns

**Files:** Create `backend/migrations/0021_owners_groups.sql`; Modify `backend/src/models.rs`.

- [ ] Tables `groups(id, name, description, created_at, updated_at)` with unique index on `lower(name)`; `group_members(group_id → groups ON DELETE CASCADE, user_id → users, PK both)`.
- [ ] `item_types.owner_user_id/owner_group_id`, `items.owner_user_id/owner_group_id` (FK, `CHECK (num_nonnulls(..) <= 1)`), index on `items(owner_user_id)`, `items(owner_group_id)`.
- [ ] `approval_steps.group_ids UUID[] NOT NULL DEFAULT '{}'`.
- [ ] Audit action list adds `SET_OWNER`.
- [ ] `Item` gains `created_by_id, owner_user_id, owner_group_id`; `ItemType` gains `owner_user_id, owner_group_id`; update `ITEM_COLUMNS`/`ITEM_TYPE_COLUMNS`.
- [ ] `cargo build --tests` passes; commit.

### Task 2: Groups API

**Files:** Create `backend/src/routes/groups.rs`; Modify `routes/mod.rs`, `lib.rs`; Test `backend/tests/owner_tests.rs`.

**Produces:** `GET/POST /api/groups`, `PATCH/DELETE /api/groups/{id}`; body `{ name, description?, member_ids }`; response `Group { id, name, description, members: [Person], created_at, updated_at }`.

- [ ] Tests `groups_crud_and_name_rules` (422 empty name, 409 duplicate "pump team" vs "Pump Team", 422 unknown member) and `group_delete_refused_while_used` (409 after it owns a table).
- [ ] Implement; tests pass; commit.

### Task 3: Owners: resolve, set, hydrate, revise, notifications

**Files:** Create `backend/src/owners.rs`, `backend/src/routes/owners.rs`; Modify `routes/items/hydrate.rs`, `models.rs` (`HydratedItem.owner: Option<OwnerView>`), `routes/items/lifecycle.rs` (revise copies owner; suspect notify), `windchill/mirror.rs` (suspect notify).

**Produces:**
- `owners::OwnerRef { kind: "user"|"group", id }`, `OwnerView { kind, id, name, source: "record"|"table"|"creator" }`
- `owners::effective_owner(conn, &Item, &ItemType) -> AppResult<Option<OwnerView>>`
- `owners::owner_recipients(conn, item_ids: &[Uuid]) -> AppResult<Vec<(Uuid, Vec<Uuid>)>>` (users to notify per record)
- `owners::user_group_ids(conn, user) -> Vec<Uuid>`
- `PUT /api/item-types/{slug}/owner { owner: OwnerRef|null }` → item type owner view; `PUT /api/items/owner { item_ids, owner: OwnerRef|null }` → hydrated items.

- [ ] Tests: `table_owner_inherited_and_record_override`, `owner_change_on_released_keeps_updated_at`, `revise_keeps_record_owner`, `bulk_owner_mixed_tables_rejected`, `windchill_record_owner_refused` (use seeded-less type with `is_external` via SQL), `suspect_notification_goes_to_group_owner`.
- [ ] Implement; tests pass; commit.

### Task 4: Approval groups

**Files:** Modify `approvals.rs` (`FlowStep.group_ids` serde default, `step_deciders` expands), `routes/approval_flows.rs` (input/view `group_ids`, `groups: [Group summary]`, validation), `routes/groups.rs` (used-in-flow check).

- [ ] Tests: `group_step_members_can_decide`, `all_rule_counts_group_members`, `emptied_group_blocks_submit`.
- [ ] Implement; existing approval tests still pass; commit.

### Task 5: My work API

**Files:** Create `backend/src/routes/my_work.rs`.

**Produces:** `GET /api/my-work` → `{ counts: { waiting, suspect, problems, in_progress, owned }, waiting: [PendingApproval-lite], suspect: [WorkItem], problems: [WorkItem + problems: [{ field_key, kind }]], in_progress: [WorkItem] }`; `WorkItem { id, item_code, revision, label, lifecycle_state, type_slug, type_name, type_icon, owner, updated_at, suspect_links }`.

- [ ] Test `my_work_sections` (owned via group, suspect, missing required, approval waiting for Priya).
- [ ] Implement with one owned-records SQL (record → table → creator, groups via `ANY`), then filter per section; commit.

### Task 6: Frontend

**Files:** `api/types.ts`, `api/client.ts`, new `routes/GroupsView.tsx`, `routes/MyWorkView.tsx`, new `components/owners/OwnerPicker.tsx`, `Layout.tsx` (nav), `App.tsx` (landing `/my-work`), `TableView.tsx` (Owner column, table owner control, "Set owner" for selection), `ApprovalFlowsView.tsx` (groups per step), `lib/activity.ts` (SET_OWNER label).

- [ ] `npm run lint && npm run build && npm run format:check` pass; Playwright screenshots of My work, Groups, grid owner; commit.

### Task 7: Docs, seed, demo

- [ ] `CLAUDE.md` API + decisions, seed groups ("Pump skid mechanical", "Quality") and table owners, demo script mention; full backend tests; PR.
