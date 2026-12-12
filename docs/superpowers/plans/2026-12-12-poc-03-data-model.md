# Workstream B: Rules, IDs, One-to-Many Links, Picker Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stop bad data at the door: column rules, the team's own part numbers as IDs, one-to-many links, and a link picker in the grid.

**Architecture:** Rules live in `field_definitions.config` and are checked by `schema_validator.rs`. Tables gain an `id_mode`. `item_links` loses its one-per-field constraint; hydration returns arrays for multi fields. Violation queries are exposed as reusable functions for Workstream D's dashboard and import.

**Tech Stack:** Rust/Axum/sqlx, PostgreSQL 16, React 18, AG Grid Community 33, cmdk.

**Spec:** `docs/superpowers/specs/2026-12-12-poc-feature-set-design.md` (F2, F3, identity under F4). Read `2026-12-12-poc-00-overview.md` first. Starts after Workstream 0 is merged.

## Global Constraints
- Migration file: `backend/migrations/0004_rules_ids_multilinks.sql`.
- Field config keys, exactly: `unique` (bool; text, number), `min`, `max` (number; number, unit_number), `pattern` + `pattern_hint` (string; text), `allow_multiple` (bool; record_link).
- `unique` counts latest revisions in Draft, In Review, Released; Obsolete ignored. Only a write that creates a new duplicate fails.
- `item_types.id_mode TEXT NOT NULL DEFAULT 'auto' CHECK IN ('auto','user')`. User IDs match `^[A-Za-z0-9][A-Za-z0-9._/-]{0,63}$`, are required on create, and unique within the table (existing `items_latest_unique` index enforces it). Error key `item_code`.
- `item_links` unique constraint becomes `(source_item_id, source_field_key, target_item_id)`; add `position INT NOT NULL DEFAULT 0`.
- Links payload: single field → target UUID string (unchanged); multi field → array of UUID strings (order = position). Hydrated `links[key]` is an object for single, an array of the same objects for multi. Lookups through a multi link → string joined with `", "` in position order.
- Adding a rule to a column with violating data succeeds; the response includes `violations: <count>`.

## Review Focus
- Unique check under concurrency: two simultaneous creates with the same value must not both succeed. → Task 1 test `test_unique_concurrent_creates_one_wins` (serialize with `SELECT … FROM item_types WHERE id = $1 FOR UPDATE` inside the transaction).
- Editing another field of a legacy duplicate still works. → Task 1 test `test_unique_existing_duplicate_does_not_block_other_edits`.
- Same target twice in one multi-link array → 422, not a DB constraint 500. → Task 3 test `test_multi_link_duplicate_target_rejected`.
- Switching a field from multi to single when records hold several links → 409. → Task 3 test `test_disable_allow_multiple_with_data_returns_409`.
- Revise with a multi link: each link independently marked suspect; release pins each. → Task 3 test `test_revise_marks_each_multi_link_suspect`.

---

### Task 1: Column rules (unique, min/max, pattern)

**Files:** Modify `backend/src/schema_validator.rs`, `backend/src/routes/item_types.rs`, `backend/src/routes/items/crud.rs`; Create `backend/src/data_quality.rs`; Test `backend/tests/rules_tests.rs`.

**Interfaces:**
- Produces:
  - `validate_field_config` accepts the new keys (rejects `min > max`, invalid regex, rule on wrong type → 422 key `config`).
  - `validate_properties(...)` adds range and pattern errors: messages `"Must be at least {min}"`, `"Must be at most {max}"`, `"{pattern_hint}"` (fallback `"Doesn't match the required format"`).
  - `pub async fn check_unique(tx, item_type_id: Uuid, field_key: &str, value: &Value, exclude_item_code: Option<&str>) -> AppResult<()>` → 422 `"Already used by {item_code}"`.
  - `pub enum ViolationKind { MissingRequired, Duplicate, OutOfRange, PatternMismatch, ObsoleteLink }` and `pub async fn find_violations(pool, item_type_id: Uuid) -> AppResult<Vec<Violation>>` with `Violation { item_id, item_code, field_key, kind }` — used by `create_field`'s `violations` count and by Workstream D.

- [ ] **Step 1: Failing tests:** `test_unique_rejects_duplicate` (422, `details.part_number == "Already used by …"`), `test_unique_ignores_obsolete`, `test_unique_existing_duplicate_does_not_block_other_edits`, `test_unique_concurrent_creates_one_wins` (two `tokio::join!` creates → one 200, one 422), `test_number_out_of_range` (`max: 100`, value 101 → `"Must be at most 100"`), `test_pattern_mismatch_uses_hint`, `test_add_rule_over_bad_data_reports_violations` (2 duplicates → `violations == 2`), `test_min_greater_than_max_rejected`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement. Use the `regex` crate; compile once per request.
- [ ] **Step 4:** `cargo test` → pass. Commit `feat: unique, range and pattern column rules`.

### Task 2: Team's own IDs (`id_mode`)

**Files:** Modify migration 0004, `backend/src/models.rs` (`ItemType.id_mode`, `CreateItemType.id_mode`, `CreateItem.item_code: Option<String>`), `backend/src/routes/item_types.rs`, `backend/src/routes/items/crud.rs`, `frontend/src/components/dialogs/NewTableDialog.tsx`, `frontend/src/routes/TableView.tsx` (new-row ID entry); Test `backend/tests/identity_tests.rs`.

**Interfaces:** Produces `id_mode` on item type JSON; `POST …/items` accepts `item_code` when `id_mode == "user"` (required) and rejects it when `"auto"`.

- [ ] **Step 1: Failing tests:** `test_user_id_mode_uses_given_code` (`"BRK-1042"` → `item_code == "BRK-1042"`, revision `"A"`), `test_user_id_mode_requires_code` (422 key `item_code`), `test_user_id_duplicate_rejected` (422 `"Already used by BRK-1042"`), `test_user_id_bad_format_rejected` (`"bad code!"` → 422), `test_auto_mode_rejects_given_code`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement; revise keeps the same code. Frontend: NewTableDialog radio "ID: our own numbers / generate codes (PRT-001)" defaulting to own numbers; grid new-row asks for the ID first.
- [ ] **Step 4:** `cargo test` and `npm run build` → pass. Commit `feat: tables can use the team's own part numbers as IDs`.

### Task 3: One-to-many links

**Files:** Modify migration 0004, `backend/src/routes/items/links.rs`, `hydrate.rs`, `crud.rs`, `lifecycle.rs` (pin/suspect loops already per link row — verify), `backend/src/schema_validator.rs`, `backend/src/routes/item_types.rs`; Test `backend/tests/multi_link_tests.rs`.

**Interfaces:**
- Produces `create_links_for_field(tx, source_id, field: &FieldDefinition, targets: &[Uuid], actor) -> AppResult<()>` (replaces the set, writes one `ADD_LINK`/`REMOVE_LINK` audit per change); hydrated shape per Global Constraints.

- [ ] **Step 1: Failing tests:** `test_multi_link_create_and_hydrate_order`, `test_multi_link_patch_replaces_set` (audit has one REMOVE and one ADD), `test_multi_link_duplicate_target_rejected`, `test_single_link_rejects_array` (422), `test_lookup_through_multi_link_joins_values` (`"Acme, Bolt Co"`), `test_revise_marks_each_multi_link_suspect`, `test_release_pins_each_multi_link`, `test_disable_allow_multiple_with_data_returns_409`, plus where-used: `test_graph_inbound_counts_multi_links`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** full `cargo test` (existing link tests must stay green). Commit `feat: one-to-many link fields`.

### Task 4: Link picker in the grid and AddColumn rule options

**Files:** Create `frontend/src/components/grid/LinkCellEditor.tsx`, `frontend/src/components/grid/LinkCellRenderer.tsx`; Modify `frontend/src/routes/TableView.tsx`, `frontend/src/components/dialogs/AddColumnDialog.tsx`, `frontend/src/components/dialogs/RecordInspectorSheet.tsx`, `frontend/src/api/{client,types}.ts`.

**Interfaces:** Consumes `GET /api/search?q=&type=<slug>` — add `type` filter param to `routes/search.rs` (with test `test_search_filters_by_type` in `backend/tests/rules_tests.rs`).

- [ ] **Step 1:** Backend `type` filter + test; `cargo test` → pass.
- [ ] **Step 2:** `LinkCellEditor`: AG Grid popup editor with a cmdk search list ("BRK-1042 · Bracket, steel"); multi fields show chips with remove and keep the list open. Renderer shows chips; suspect links get the existing suspect styling.
- [ ] **Step 3:** AddColumnDialog: per-type rule controls (Unique toggle; Min/Max; Pattern + "Hint shown to users"; "Allow multiple"). After save, if `violations > 0`, toast "{n} existing records break this rule. See Data quality."
- [ ] **Step 4:** `npm run build` → pass; screenshot the picker on a single and a multi field and the AddColumn rules. Commit `feat: link picker and column rule options`.
