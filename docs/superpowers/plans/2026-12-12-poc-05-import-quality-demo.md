# Workstream D: Import, Data Quality, Editing, Demo Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn a messy spreadsheet into a clean linked table with a dry run, show data quality as a number, give the grid spreadsheet habits, and package the executive demo.

**Architecture:** Server-side parsing (`calamine` for .xlsx, `csv` for .csv) into rows, then the same validation as the API (B's `validate_properties`, `check_unique`, link resolution) in one transaction, rolled back on dry run. Dashboard reuses B's `find_violations`.

**Tech Stack:** Rust/Axum (multipart), calamine, csv, PostgreSQL 16, React 18, AG Grid Community 33.

**Spec:** `docs/superpowers/specs/2026-12-12-poc-feature-set-design.md` (F4, F5, F6, F11). Read `2026-12-12-poc-00-overview.md` first. Starts after Workstreams 0 and B are merged; Task 6 needs C merged too.

## Global Constraints
- Migration file: `backend/migrations/0006_import.sql` (adds audit action `IMPORT`, `audit_logs.import_batch_id UUID NULL`).
- Limits: 10 MB file (`IMPORT_BODY_LIMIT` from A; if A isn't merged yet, set the route's `DefaultBodyLimit` to the same value), 20,000 data rows → 422 `"File has {n} rows; the limit is 20,000."`.
- Link cells match the target's `item_code`, then its label field; case-insensitive, trimmed. Multi-link cells split on `,` or `;`. Unmatched → row error `"No {Table} called '{value}'"`; never auto-created.
- Identity column match + "Update existing" off → row status `duplicate`. On → update, but if the matched record is `InReview`, `Released` or `Obsolete` → row error `"{code} is {state}; create a new revision first."`.
- Commit imports valid rows only, one transaction, one `IMPORT` audit entry per record sharing an `import_batch_id`.
- Problem-rows CSV = original columns + `error` column.

## Review Focus
- Excel cells that are dates, formulas, or numbers stored as text: use calamine's cached values; numbers-as-text accepted for number fields when they parse. → Task 1 test `test_import_numeric_text_and_formula_values`.
- Blank trailing rows and a header row with blank/duplicate names: blanks skipped; duplicate headers → 422 naming them. → Task 1 test `test_import_blank_rows_and_duplicate_headers`.
- Two rows in the same file with the same ID or unique value: second is a `duplicate` error (within-file check), not a DB 500. → Task 2 test `test_import_in_file_duplicates_flagged`.
- CSV encoding: UTF-8 with BOM and Windows-1252 (Excel "CSV") both read correctly. → Task 1 test `test_import_csv_bom_and_cp1252`.
- Paste of a block larger than the remaining rows/columns: extra columns ignored with a toast, rows beyond the end not created silently. → Task 5 manual step.

---

### Task 1: File parsing and preview

**Files:** Create `backend/src/import/mod.rs`, `backend/src/import/parse.rs`, `backend/src/routes/imports.rs`; Modify `backend/Cargo.toml` (`calamine`, `csv`, `encoding_rs`, axum `multipart` feature), `lib.rs`; Test `backend/tests/import_tests.rs` with fixtures in `backend/tests/fixtures/`.

**Interfaces:**
- Produces `pub struct ParsedSheet { pub headers: Vec<String>, pub rows: Vec<Vec<CellValue>> }`, `pub enum CellValue { Empty, Text(String), Number(f64), Bool(bool) }`, `pub fn parse_upload(filename: &str, bytes: &[u8]) -> AppResult<ParsedSheet>` (first sheet only).
- `POST /api/imports/preview` (multipart `file`) → `{ headers, sample_rows (first 20), row_count, guessed_types: { header: "text"|"number"|"boolean"|"enum" } }`. Enum guessed when ≤ 12 distinct values over ≥ 20 rows.

- [ ] **Step 1: Failing tests:** `test_preview_xlsx`, `test_preview_csv`, `test_import_numeric_text_and_formula_values`, `test_import_blank_rows_and_duplicate_headers`, `test_import_csv_bom_and_cp1252`, `test_import_row_limit`, `test_unsupported_extension_returns_400`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** pass. Commit `feat: parse xlsx/csv uploads with preview`.

### Task 2: Dry run and commit

**Files:** Create `backend/src/import/run.rs`, migration 0006; Modify `routes/imports.rs`, `lib.rs`; Test `backend/tests/import_tests.rs`.

**Interfaces:**
- Consumes B: `validate_properties`, `check_unique`, `create_links_for_field`, `id_mode`; 0: `Actor`, `insert_audit`.
- Produces `POST /api/item-types/{slug}/import?dry_run=true|false` multipart `file` + `options` JSON `{ id_column: string|null, mapping: { "<header>": "<field_key>" | null }, update_existing: bool }` → `{ batch_id, summary: { ok, error, duplicate, updated }, rows: [{ row_number, status: "ok"|"error"|"duplicate"|"updated", item_code, errors: { field_key: message } }] }`. Problem rows are not stored: the client downloads them by repeating the dry-run request with `&format=problems_csv`.

- [ ] **Step 1: Failing tests:** `test_dry_run_saves_nothing`, `test_commit_saves_only_valid_rows`, `test_link_matched_by_code_and_label_case_insensitive`, `test_unmatched_link_is_row_error`, `test_multi_link_cell_split`, `test_import_in_file_duplicates_flagged`, `test_update_existing_off_marks_duplicate`, `test_update_existing_on_updates_draft`, `test_update_existing_released_is_error`, `test_import_audit_shares_batch_id`, `test_problems_csv_has_error_column`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement: one transaction; process rows with a savepoint each so one bad row doesn't abort others; dry run rolls back. **Step 4:** pass. Commit `feat: import dry run and commit`.

### Task 3: Import wizard UI

**Files:** Create `frontend/src/components/dialogs/ImportDialog.tsx`; Modify `TableView.tsx` (toolbar "Import"), `Layout.tsx` ("New table from spreadsheet" in the new-table menu), `frontend/src/api/{client,types}.ts`.

- [ ] **Step 1:** Steps: Upload → Map columns (dropdown per header: existing field, "New column" with guessed type when creating a table, or Ignore; pick the ID column) → Check (dry-run summary cards "1,204 ready · 37 problems · 12 already exist", filterable problem list, "Download problem rows") → Import (commit, then toast with link to Activity filtered by the batch).
- [ ] **Step 2:** "New table from spreadsheet" creates the table (id_mode `user`) via existing `POST /api/item-types` with the mapped fields, then runs the same steps.
- [ ] **Step 3:** `npm run build` → pass; screenshot each step with the messy fixture. Commit `feat: spreadsheet import wizard`.

### Task 4: Data quality dashboard

**Files:** Create `backend/src/routes/quality.rs`, `frontend/src/routes/QualityView.tsx`; Modify `lib.rs`, `App.tsx` (`/quality`), `Layout.tsx` (sidebar "Data quality"), `TableView.tsx` (accept `?issue=<kind>&field=<key>` filter); Test `backend/tests/quality_tests.rs`.

**Interfaces:** Consumes B `find_violations`. Produces `GET /api/quality` → `{ overall_clean_pct, tables: [{ slug, name, record_count, clean_pct, counts: { missing_required, duplicate, out_of_range, pattern_mismatch, obsolete_link } }] }` and `GET /api/quality/{slug}/items?kind=` → item ids. `clean_pct` = records with zero violations / record count (100 when empty), latest revisions only, Obsolete excluded.

- [ ] **Step 1: Failing tests:** `test_quality_counts_each_kind`, `test_quality_clean_pct`, `test_quality_empty_table_is_100`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement endpoint and page: big overall % at top, one card per table, each count links to `/t/{slug}?issue=…`. **Step 4:** pass, `npm run build`. Commit `feat: data quality dashboard`.

### Task 5: Paste, export, where-used

**Files:** Create `frontend/src/components/grid/pasteHandler.ts`, `frontend/src/components/dialogs/WhereUsedSection.tsx`; Modify `TableView.tsx`, `RecordInspectorSheet.tsx`; Backend: Create `PATCH /api/item-types/{slug}/items/bulk` in `routes/items/crud.rs`; Test `test_bulk_patch_all_or_nothing` in `backend/tests/import_tests.rs`.

**Interfaces:** `bulk` body `{ updates: [{ id, expected_updated_at, properties }] }` → 200 with hydrated items, or 422 `{ details: { "<row_index>.<field_key>": message } }` with nothing saved; 409 if any is stale or locked.

- [ ] **Step 1:** Backend bulk endpoint + test → pass.
- [ ] **Step 2:** `pasteHandler`: on Ctrl/Cmd+V in the grid, parse TSV from clipboard, map onto editable columns from the focused cell, skip locked rows (toast count), send bulk; on 422 highlight failing cells.
- [ ] **Step 3:** Toolbar "Export CSV" via `api.exportDataAsCsv({ fileName: '{slug}-{yyyy-mm-dd}.csv' })`.
- [ ] **Step 4:** Inspector "Where used": inbound links grouped by table, "Used by {n} {table}", each expandable to codes; from `GET /api/items/{id}/graph`.
- [ ] **Step 5:** `npm run build` → pass; screenshot paste result and Where used. Commit `feat: paste from Excel, CSV export, where-used`.

### Task 6: Demo data, messy spreadsheet, demo script

**Files:** Modify `backend/src/seed.rs`; Create `demo/messy-parts-list.xlsx` (generated by `demo/make_messy.py` using openpyxl, committed with the script), `docs/demo-script.md`.

- [ ] **Step 1:** Seed (id_mode `user`): Suppliers (~8), Parts (~60, multi-link Approved Suppliers, unique Part Number, Weight kg 0–500), Assemblies (~10, multi-link Parts), Requirements (~15), Tests (~20, multi-link Requirements); mix of Draft, In Review, Released; seeded activity across all four users.
- [ ] **Step 2:** `messy-parts-list.xlsx`: 120 rows with 5 supplier typos ("Acme Ltd." vs "Acme Ltd"), 4 duplicate part numbers, 6 missing required values, 3 out-of-range weights, 2 unknown suppliers.
- [ ] **Step 3:** `docs/demo-script.md`: 15-minute walkthrough in three acts matching the spec's themes (time saved + data quality: import the messy file, dry run, fix, dashboard % rises; reliability: locked release, edit conflict in two tabs, CI badge, restore drill; security: activity log filtered by user, approvals with self-approval refused, SECURITY.md). Each step names the exact click path and what to say.
- [ ] **Step 4:** Fresh stack (`docker compose down -v && up` or local equivalent): run the script end to end; every step behaves as written. Commit `feat: demo dataset, messy sample and demo script`.
