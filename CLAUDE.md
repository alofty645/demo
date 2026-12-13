# PLM Platform - Phase 1: Custom Table & Graph Data Engine MVP

A graph-native, low-code Product Lifecycle Management platform for engineers to define relational tables, link records across tables, manage revisions, and track downstream change impact ("suspect links").

## Repository Layout

```
├── CLAUDE.md                 # This file - architecture, commands, decisions
├── SECURITY.md               # What is hardened now vs with real sign-in
├── .env.example              # Copy to .env; Compose refuses to start without it
├── docker-compose.yml        # Full stack orchestration (only web is published)
├── docker-compose.dev.yml    # Publishes db (5433) and api (8080) on 127.0.0.1 for dev
├── .github/workflows/ci.yml  # fmt, clippy, tests, lint, build, cargo/npm audit
├── ops/backup/               # backup service image + backup.sh (pg_dump, retention)
├── scripts/restore.sh        # Restore a dump (refuses non-empty DB without --force)
├── docs/restore-drill.md     # Backup/restore drill steps and last result
├── docs/entra-id-setup.md    # IT guide: Entra app registration, roles, env vars
├── docs/windchill-setup.md   # IT/Windchill admin guide: WRS, service account, env vars, guesses
├── scripts/mock-entra/       # Dev-only mock Entra ID (node, localhost) for trying sign-in
├── backend/
│   ├── Cargo.toml
│   ├── Cargo.lock
│   ├── Dockerfile
│   ├── migrations/
│   │   ├── 0001_initial_schema.sql
│   │   ├── 0002_lifecycle_and_lookups.sql
│   │   ├── 0003_users_and_concurrency.sql
│   │   ├── 0004_rules_ids_multilinks.sql
│   │   ├── 0005_activity_approvals.sql
│   │   ├── 0006_import.sql
│   │   ├── 0007_dashboards.sql
│   │   ├── 0008_revision_history_baselines.sql
│   │   ├── 0009_approval_flows_notifications.sql
│   │   ├── 0010_entra_sign_in.sql
│   │   ├── 0011_saved_views.sql
│   │   ├── 0012_multi_table_baselines.sql
│   │   ├── 0013_windchill.sql
│   │   ├── 0014_date_columns_and_charts.sql
│   │   ├── 0015_calculated_columns.sql
│   │   ├── 0016_shared_dashboards.sql
│   │   ├── 0017_format_rules.sql
│   │   ├── 0018_scheduled_reports.sql
│   │   ├── 0019_attachments.sql
│   │   ├── 0020_windchill_pulls_and_history_charts.sql
│   │   ├── 0021_owners_groups.sql
│   │   ├── 0022_dashboard_notes.sql
│   │   └── 0023_design_drafts.sql
│   ├── src/
│   │   ├── main.rs           # Thin entrypoint
│   │   ├── lib.rs            # Router builder, app state
│   │   ├── error.rs          # Error types with IntoResponse
│   │   ├── models.rs         # Domain models with FromRow
│   │   ├── schema_validator.rs # Property validation and column rules
│   │   ├── data_quality.rs   # Unique checks and rule-violation scan
│   │   ├── graph_engine.rs   # Links, lookups, suspect propagation
│   │   ├── snapshot.rs       # Record snapshots and field/link diff (revisions, baselines)
│   │   ├── dates.rs          # `date` column parsing (ISO, day-first, 4 Mar 2027)
│   │   ├── formula.rs        # calculated (`formula`) columns: parse, check, evaluate
│   │   ├── approvals.rs      # Approval flow steps, deciders (people + groups), notifications
│   │   ├── owners.rs         # Effective owner (record → table → creator), group members, owned-by SQL
│   │   ├── design/           # design drafts: open/edit scope (mod.rs), diff, submit/approve/reject, publish + design audit (review.rs), table drafts as replayed edits (table.rs)
│   │   ├── attachments.rs    # file type allow-list + content check, names, blob storage, revise copy
│   │   ├── import/           # parse (xlsx/csv) and run (dry run/commit)
│   │   ├── audit.rs          # audit_logs / outbox_events row helpers
│   │   ├── actor.rs          # Actor extractor: signed-in user, or X-Acting-As in demo mode
│   │   ├── auth.rs           # AUTH_MODE demo|entra, Entra token checks, sign-in middleware
│   │   ├── rate_limit.rs     # per-person token buckets for Windchill calls and imports
│   │   ├── windchill/        # config (env), client (WRS OData, GET only), mirror, sync, scheduled pulls (pulls.rs), mock
│   │   ├── bin/mock-windchill.rs # Stand-in Windchill for demos and tests (compose profile)
│   │   ├── routes/
│   │   │   ├── mod.rs
│   │   │   ├── health.rs
│   │   │   ├── item_types.rs
│   │   │   ├── items/        # crud, lifecycle, hydrate, links, audit, revisions, approval
│   │   │   ├── baselines.rs  # save, view, compare with today
│   │   │   ├── imports.rs    # preview and import
│   │   │   ├── quality.rs    # data quality dashboard
│   │   │   ├── dashboards/   # per-table charts (mod.rs), shared dashboards (shared.rs), scheduled reports (reports.rs), chart engine (engine.rs), past-day values (history.rs), commentary blocks (notes.rs)
│   │   │   ├── graph.rs      # relationship map (records + links across tables)
│   │   │   ├── impact.rs     # impact view: what a record or change notice reaches back through links
│   │   │   ├── approval_flows.rs # per-table approval flow builder
│   │   │   ├── notifications.rs  # the acting user's notifications
│   │   │   ├── users.rs
│   │   │   ├── views.rs      # each person's saved grid views per table
│   │   │   ├── format_rules.rs # conditional formatting rules per table (shared)
│   │   │   ├── groups.rs     # groups of people (own tables/records, approve steps)
│   │   │   ├── owners.rs     # set table owner / records' own owner
│   │   │   ├── design.rs     # design draft review, lists, decisions; shared dashboard owner and flow
│   │   │   ├── my_work.rs    # the acting person's work: approvals, suspects, rule problems, drafts
│   │   │   ├── attachments.rs # list, upload, download, remove files on a record
│   │   │   ├── windchill.rs  # status, search, resolve, sync, Windchill reference columns
│   │   │   └── search.rs
│   │   └── seed.rs           # Demo data seeder
│   └── tests/
│       ├── graph_integrity_tests.rs
│       └── windchill_tests.rs
└── frontend/
    ├── package.json
    ├── package-lock.json
    ├── Dockerfile
    ├── nginx.conf
    ├── vite.config.ts
    ├── tsconfig.json
    ├── index.html
    └── src/
        ├── main.tsx
        ├── App.tsx
        ├── api/              # API client and types
        ├── components/
        │   ├── ui/           # shadcn/ui components
        │   ├── layout/       # Sidebar, header
        │   ├── grid/         # AG Grid config, Excel-style selection/fill/undo, views, status bar, formatting, group by, find/replace, .xlsx export
        │   ├── dashboard/    # Table + shared dashboards, chart builder (live preview), ECharts, drill-down, export, commentary (NoteBody/NoteDialog)
        │   ├── approvals/    # Diff view, flow steps
        │   ├── design/       # DraftBar (edit / submit / discard a dashboard draft), dashboard owner and approvers
        │   ├── windchill/    # WC mark, open-in-Windchill link, sync panel
        │   └── dialogs/      # AddColumn, NewTable, etc.
        └── routes/           # Page components (ImpactView: impact of a change)
```

## Architectural Invariants

1. **No dynamic DDL** - User tables/columns exist only as rows in `item_types`/`field_definitions`. Values stored in `items.properties` (JSONB). Runtime code never runs CREATE/ALTER TABLE.

2. **Explicit graph edges** - Cross-record references live only in `item_links`. A `record_link` key must never appear in `items.properties`.

3. **All writes are transactional** - Every mutating endpoint does its data change, `audit_logs` rows, and `outbox_events` rows in a single DB transaction.

4. **Released is immutable** - Items in `Released` or `Obsolete` cannot be edited. To change them, create a new revision.

5. **Phase 2 hooks exist now** - `item_types.is_external/external_source`, `items.classification/external_id/external_url`, `item_links.metadata`, `outbox_events`, and `items.search_text` are present for future Windchill OData sync.

## Build, Test, and Run Commands

### Full Stack (Recommended)
```bash
# One-time: create .env and set a real password
cp .env.example .env

# Start everything from clean state
docker compose down -v && docker compose up -d --build

# Check health
curl http://localhost:3000/api/health

# View logs
docker compose logs -f api
docker compose logs -f web
```

### Backend Development
```bash
cd backend

# Check compilation
cargo check

# Run lints
cargo clippy

# Run tests (db published on 127.0.0.1:5433 by the dev override; use your .env credentials)
docker compose -f docker-compose.yml -f docker-compose.dev.yml up -d db
DATABASE_URL="postgres://plm:<password>@localhost:5433/plm" cargo test

# Format code
cargo fmt
```

### Frontend Development
```bash
cd frontend

# Install dependencies
npm ci

# Type check and build
npm run build

# Format (CI runs format:check)
npm run format

# Development server (proxies /api to localhost:8080; start the api with docker-compose.dev.yml)
npm run dev
```

### Docker Commands (if cargo/node not installed locally)
```bash
# Backend check
docker run --rm -v "$PWD/backend:/app" -w /app rust:1-slim-bookworm cargo check

# Frontend build
docker run --rm -v "$PWD/frontend:/app" -w /app node:22-alpine sh -c "npm ci && npm run build"
```

## API Contract Summary

### Identity
- `AUTH_MODE=demo` (default): every request may send `X-Acting-As: <user id>`; missing = Sam Lee, unknown/malformed = 400 `BAD_REQUEST`
- `AUTH_MODE=entra` (+ `ENTRA_TENANT_ID`, `ENTRA_CLIENT_ID`; optional `ENTRA_API_SCOPE`, `ENTRA_AUTHORITY`, `ENTRA_ENGINEER_ROLE`, `ENTRA_APPROVER_ROLE`): every `/api` route except `/api/health` and `/api/auth/config` needs `Authorization: Bearer <Entra access token>` (401 `UNAUTHORIZED` + `WWW-Authenticate: Bearer`); no PLM app role = 403; Entra keys unreachable = 503 `SERVICE_UNAVAILABLE`; `X-Acting-As` ignored
- `GET /api/auth/config` (public) → `{ mode: "demo" }` or `{ mode: "entra", authority, client_id, tenant_id, scopes }`
- `GET /api/me` → the acting/signed-in user `{ id, name, title, role }`
- `GET /api/users` → `[{ id, name, title, role }]` (role `Engineer` | `Approver`); in entra mode only people who have signed in

### Startup settings and rate limits
- `SEED_DEMO=true|1|yes` seeds the HX-200 demo into a database with no tables of its own; unset/empty/false = start empty; other values fail startup. `.env.example` sets it to true; tests and `seed::run_seeder` are unaffected
- Per person (actor id), in API memory: live Windchill calls (`/api/windchill/search`, `resolve`, `sync`, `pulls/preview`) `RATE_LIMIT_WINDCHILL_PER_MINUTE` (default 60) and uploads (`/api/imports/preview`, `/api/item-types/{slug}/import`, dry runs included) `RATE_LIMIT_IMPORTS_PER_MINUTE` (default 30); 0 = off, bad values fail startup; past it 429 `RATE_LIMITED` with `Retry-After` seconds. `main` adds `rate_limit::RateLimits` as an `Extension`; routers without one (tests, seeder) are unlimited

### Health & Search
- `GET /api/health` → 200 `{ status: "ok", db: "ok" }`, or 503 `{ status: "error", db: "error" }` when the database doesn't answer within 3 s
- `GET /api/search?q=<query>&limit=20&type=<slug>` → array of matching items; with `type`, an empty `q` lists that table

### Item Types (Tables)
- `GET /api/item-types` → all types with item counts and fields
- `POST /api/item-types` → create type with optional initial fields; `id_mode` `auto` (default, needs `code_prefix`) or `user` (team's own IDs, prefix derived)
- `GET /api/item-types/{slug}` → type with ordered fields
- `POST /api/item-types/{slug}/fields` → add field; response includes `violations` (records breaking its rules)
- `PATCH /api/item-types/{slug}/fields/{field_id}` → change `config` rules / `is_required`; returns `violations`; 409 when turning off `allow_multiple` while records hold several links
- `DELETE /api/item-types/{slug}/fields/{field_id}` → remove field (409 if in use)

### Items (Records)
- `GET /api/item-types/{slug}/items` → hydrated latest-revision rows
- `POST /api/item-types/{slug}/items` → create item with properties and links; `item_code` required for `user` tables, rejected for `auto`
- `GET /api/items/{id}` → hydrated item with type info and revision list
- `PATCH /api/items/{id}` → update properties/links/classification; body must include `expected_updated_at` (422 if missing, 409 `EDIT_CONFLICT` with `details: { current, changed_by, changed_at }` if stale)
- `POST /api/items/{id}/release` → release item (pins links, 409 if suspects exist)
- `POST /api/items/{id}/revise` → create new revision from released item
- `GET /api/items/{id}/graph` → outbound and inbound links
- `GET /api/items/{id}/revisions` → every revision oldest first: `{ id, revision, lifecycle_state, is_latest, created_at, created_by, released_at, released_by, updated_at, changes_from_previous }`
- `GET /api/items/compare?from=<id>&to=<id>` → `{ from, to, changes: [{ key, name, kind: field|link, before, after }] }`; link sides are `[{ target_id, item_code, revision, label }]`; 400 if the records are in different tables
- `GET /api/items/{id}/audit` → audit trail across all revisions; link rows (ADD_LINK, REMOVE_LINK, MARK_SUSPECT) carry `link_target` ("CODE Rev X")

### Column rules (in `field_definitions.config`)
- `unique` (text, number), `min`/`max` (number, unit_number), `pattern` + `pattern_hint` (text, whole value must match), `allow_multiple` (record_link)
- Links payload: single field → UUID string or null; multi field → array of UUIDs in order. Hydrated `links[key]` is an object for single fields and an array for multi fields; lookups through a multi link join values with ", "

### Spreadsheet import (multipart `file`, plus `options` JSON for runs)
- `POST /api/imports/preview` → `{ headers, sample_rows (20), row_count, guessed_types, enum_options }`; .xlsx/.xlsm/.csv only (400 otherwise, .xls/.ods asked to resave as .xlsx), 10 MB, 20,000 rows, 500 columns, 2,000,000 filled cells (422); parsed on the blocking pool, worksheets read cell by cell so a sheet's declared size never sets memory
- `POST /api/item-types/{slug}/import?dry_run=true|false` with `options` `{ id_column, mapping: { header: field_key|null }, update_existing }` → `{ batch_id, summary: { ok, error, duplicate, updated }, rows: [{ row_number, status, item_code, errors }] }`; `dry_run` defaults to true; `&format=problems_csv` returns the problem rows as CSV with an `error` column
- Link cells match the target's ID then its label (case-insensitive, trimmed); multi-link cells split on `,`/`;`; unmatched → row error, never created
- Each committed record writes one `IMPORT` audit row with the shared `import_batch_id`; `GET /api/activity?batch=<id>` filters to one import

### Data quality
- `GET /api/quality` → `{ overall_clean_pct, tables: [{ slug, name, icon, record_count, clean_pct, counts: { missing_required, duplicate, out_of_range, pattern_mismatch, obsolete_link } }] }`
- `GET /api/quality/{slug}/items?kind=&field=` → ids of the records behind a count

### Bulk edit (paste from Excel)
- `PATCH /api/item-types/{slug}/items/bulk` `{ updates: [{ id, expected_updated_at, properties }] }` → hydrated items; all or nothing: 422 details keyed `"{row}.{field}"`, 409 if any row is stale or locked

### Groups, owners and My work
- `GET /api/groups` → `[{ id, name, description, members: [{ id, name }], created_at, updated_at }]` by name; `POST` `{ name, description?, member_ids? }`; `PATCH /api/groups/{id}` `{ name?, description? (null clears), member_ids? }`; `DELETE` (204); 422 empty/long name or unknown member, 409 a name in use (case-insensitive) or deleting a group that owns a table/record or is in an approval flow. Changes write a `GROUP_CHANGED` outbox event, no audit row
- An owner is `{ kind: user|group, id }`. `GET|PUT /api/item-types/{slug}/owner` `{ owner | null }` → `{ slug, owner }`: the table's default owner (outbox `TABLE_OWNER_CHANGED`)
- `PUT /api/items/owner` `{ item_ids, owner | null }` → hydrated items: the records' own owner (null = back to the table's); one table only (422), max 2000, any lifecycle state, `updated_at` untouched; Windchill records 409 `RECORD_LOCKED`; one `SET_OWNER` audit row per changed record (values are names) + outbox `OWNER_CHANGED`; revise copies it
- Hydrated records carry `owner: { kind, id, name, source: record|table|creator }` (record's own, else the table's, else the revision's creator)
- Suspect-link notifications go to the effective owner (every member for a group)
- Approval steps take `group_ids` beside `approver_ids`; deciders = named people + current group members (nobody named = every Approver); `all` needs 2+ deciders after expanding groups
- `GET /api/my-work` → `{ counts: { waiting, suspect, problems, in_progress, owned }, waiting: [PendingApproval], suspect|problems|in_progress: [{ id, item_code, revision, label, lifecycle_state, type_slug, type_name, type_icon, owner, updated_at, suspect_links, problems: [{ field_key, field_name, kind }] }] }`; owned = latest non-Obsolete records of the app's own tables whose effective owner is the person or a group they're in; max 100 per list. The app lands on `/my-work`

### Saved grid views (per person, per table)
- `GET /api/item-types/{slug}/views` → the acting user's views by name: `[{ id, name, state, created_at, updated_at }]`
- `POST /api/item-types/{slug}/views` `{ name, state }`; `PATCH .../views/{id}` `{ name?, state? }`; `DELETE .../views/{id}`
- `state` is opaque to the server (JSON object, max 64 KB): the browser stores `{ version: 1, columns: <AG Grid column state>, filter: <filter model>, groupBy?: <column key> }`
- 422 empty/long name or non-object state, 409 a name the person already uses on that table (case-insensitive) or more than 50 views, 404 for another person's view

### Conditional formatting (shared per table)
- `GET /api/item-types/{slug}/format-rules` → `{ rules, updated_at }`; `PUT` `{ rules }` replaces the list (max 30, first matching rule wins per cell/row)
- Rule `{ field_key, operator: lt|lte|gt|gte|eq|ne|contains|blank|not_blank, value?, compare_to?, color: red|amber|green|blue|purple|grey, apply_to: cell|row }`; `compare_to` names another column of the same kind instead of `value`; ordered operators need number/unit_number/formula/lookup or date columns, `contains` text; 422 details keyed by rule index
- Saving writes a `FORMAT_RULES_CHANGED` outbox event (no audit row: it changes how data looks, not the data)

### Rollup columns
- A `lookup` field may set `config.aggregate`: `sum|avg|min|max|count` over the linked records' column instead of joining the values; non-count needs a number/unit_number/formula/lookup target; returns a number, or `{ value, unit }` when every value shares a unit; `count` counts non-blank values

### Table dashboards (each table opens on its Dashboard tab; the grid is the Table tab, `?view=table`)
- `GET /api/item-types/{slug}/dashboard?tz=<IANA>&filters=<JSON>` → `{ summary: { records, draft, in_review, released, clean_pct }, charts: [{ id, title, kind, config, position, data }] }`; `filters` (dashboard filters) narrow the summary and every chart; the browser keeps them in the page URL (`?filters=`)
- Filter: `{ column, values?: [key|null], step?, min?, max? }`; `values` keeps records with any of those bucket keys (null = blank; date keys are the step's first day), `min`/`max` keep numbers or ISO dates in range (inclusive); 422 for unknown columns or ranges on non-number/date columns
- `POST /api/item-types/{slug}/dashboard/charts` `{ title, kind, config }`; `PATCH|DELETE .../charts/{id}`; `PUT .../dashboard/order` `{ chart_ids }` (409 unless it names every chart once)
- Every kind except `line` takes `config.filters` (the chart's own conditions, on top of the dashboard's)
- `bar`/`pie`/`table`/`trend` config `{ group_by: <text|enum|boolean|record_link|date key> | "lifecycle_state", step?: day|week|month|quarter|year (date columns, default month), split_by?, split_step?, measure: count|sum|avg|min|max, value_field: <number key> }` → `data { group, split?, series?, buckets: [{ key, label, count, value, parts? }], measure, unit, records }`; pie: count/sum only, no split; `trend` needs a date `group_by`, optional `cumulative` (count/sum); date buckets run first to last with empty steps filled (max 400), enum and lifecycle follow their order, others largest first, blank last; splits past 8 series fold into `__other__`; a multi-link record counts under each target
- `scatter` config `{ x_field, y_field (number or date), color_by? }` → `data { x, y, color, series, points: [{ id, code, label, x, y, group }], records, plotted, truncated }` (max 2000 points)
- `history` ("Over time") config `{ group_by?: <own text|enum|boolean key> | "lifecycle_state", measure: count|sum|avg|min|max, value_field?: <own number key>, filters? }` → the `trend` data shape with one bucket per day (in `tz`, max 365, from the first record's creation): each record's values at the end of that day, rebuilt from the audit log (UPDATE_FIELD/IMPORT old values undone backwards; lifecycle replayed from SUBMIT/REJECT/APPROVE/RELEASE/REVISE; Windchill tables always Released). Records count from the day they were created; `filters` pick records by today's values; dashboard filters work the same
- `kpi` config `{ measure, value_field? }` → `data { value, records, measure, unit }`
- `line` config `{ series: [created|submitted|released], cumulative }` → `data { dates, series: [{ key, label, values }] }`, one point per day (in `tz`) from the first event to today, max 365 days; created = CREATE or a new-record IMPORT, released = RELEASE or APPROVE; dashboard filters keep only the matching records' events
- `GET /api/item-types/{slug}/dashboard/records?group_by=&step=&key=&split_by=&split_step=&split_key=&filters=` → ids of the current records in one bar/slice/part/cell (no `key` = blank bucket); the grid opens them via `?view=table&chart_sel=<JSON selection>&chart_label=`
- `GET /api/item-types/{slug}/dashboard/values?column=` → `[{ key, label, count }]` for picking filter values
- A chart whose column was removed returns `data: { problem }` instead of failing
- Chart columns may be link paths: `<link key>.<column key>` (up to 3 links, e.g. `approved_suppliers.country`) anywhere a column is named (group_by, split_by, value_field, x/y/color, filters); a record linked to several targets counts once per distinct value; lookups are read as their path
- `POST /api/item-types/{slug}/dashboard/preview?tz=&filters=` `{ kind, config }` → `{ config, data }` for an unsaved chart (builder preview and drill-down); same validation as saving

### Shared dashboards (charts from several tables; `/dashboards` in the app)
- `GET /api/dashboards` → `[{ id, name, description, chart_count, tables: [{ slug, name, icon }], created_by, created_at, updated_at }]` by name
- `POST /api/dashboards` `{ name, description? }`; `PATCH /api/dashboards/{id}` `{ name?, description? (null clears) }`; `DELETE /api/dashboards/{id}` (its charts go too); 422 empty/long name, 409 a name another dashboard uses (case-insensitive)
- `GET /api/dashboards/{id}?tz=&filters=` → summary + `filters` + `charts: [{ ...chart, type_slug, type_name, type_icon, filters, skipped_filters, data }]`; each chart is worked out exactly as on its table's tab
- Dashboard filters (same shape as table filters, kept in the page URL) apply to each chart whose table has the column (own column, `lifecycle_state`, or a link path); other charts list the column in `skipped_filters`; 422 if no chart's table can apply a filter
- `GET /api/dashboards/{id}/values?column=` → values merged by key across the dashboard's tables that have the column
- `POST /api/dashboards/{id}/charts` `{ table: <slug>, title, kind, config }` (422 unknown table or column); `PATCH|DELETE .../charts/{chart_id}` (the table stays); `PUT /api/dashboards/{id}/order` `{ chart_ids }`; max 24 charts
- Shared charts are `dashboard_charts` rows with `dashboard_id` set; a table's own tab shows only rows with `dashboard_id` NULL. Drill-down, values and record lookups use the chart's table endpoints
- Export is in the browser: per chart PNG (the ECharts SVG drawn to a 2x canvas) and CSV (`lib/chartExport.ts`, UTF-8 BOM, formula-looking text prefixed with `'`); "Save as PDF" prints the shared dashboard (print styles in `index.css`, A4 landscape)

### Commentary blocks (`note` kind, on table and shared dashboards)
- A dashboard item with `kind: "note"` and config `{ text, values: [{ name, table, measure: count|sum|avg|min|max|percent, value_field?, filters?, of_filters? (percent only), places? (0-3) }], rag_rules?: [{ value, operator: lt|lte|gt|gte|eq|ne, threshold, color: red|amber|green }], default_color? }`; text max 4000, max 12 values (names `[a-z][a-z0-9_]{0,31}`), max 10 rules; every `{name}` in the text must be a value; 422 details keyed `text`, `values.{i}.{field}`, `rag_rules.{i}.{field}`
- `percent` = records matching `filters` out of those matching `of_filters` (default all), shown and compared as 0-100
- `data { values: { name: { value, unit, records, display } | { problem } }, rag: { color, rule (index or null for the default) } | null, updated_by, updated_at }`; values use the chart engine over current records (link paths and Windchill tables work); dashboard filters narrow values over the tables they apply to (on a shared dashboard, tables that have charts there); rules are checked in order, first match wins, a value that can't be worked out matches nothing
- Each create/update keeps a version in `dashboard_note_versions` (title, config, who, when); `GET /api/dashboard-notes/{id}/versions` → `[{ title, text, saved_by, saved_at }]` newest first (max 50)

### Design drafts and approvals (dashboards and table design)
- `DESIGN_APPROVALS` (default on; `off|false|0` turns it off) is read in `main` into a `design::DesignPolicy` extension; `build_router`/`build_router_with` (tests of other features, the seeder) run with it off, `build_router_with_design(pool, policy)` picks. Draft endpoints work either way
- With approvals on, every chart/commentary write (create, update, delete, order) on a table tab or shared dashboard, and a shared dashboard's rename, owner and flow, need `?draft=<id>` of the caller's open draft: without it 409 `DRAFT_REQUIRED`; another person's draft 403; a draft in review 409 `DRAFT_IN_REVIEW`; a closed one 409 `DRAFT_CLOSED`. Creating a table or a shared dashboard stays direct
- `POST /api/item-types/{slug}/dashboard/draft`, `POST /api/dashboards/{id}/draft` → `{ id, state, author, author_id, reject_comment, rejected_by, changes }`: the caller's open draft, opened if none (live charts copied as `dashboard_charts` rows with `draft_id` and `source_chart_id`); one open draft per target, someone else's = 409 `DRAFT_OPEN` (`details.author`)
- Reads take `?draft=` too (anyone may view an open draft): `GET .../dashboard?draft=`, `GET /api/dashboards/{id}?draft=` add `draft`; live views add `open_draft` (`{ id, state, author, author_id }`) when someone has one. Live reads never include draft rows. Draft notes record no versions until publish
- Shared dashboards have `owner` (`{ kind, id, name }`) and their own flow: `GET|PUT /api/dashboards/{id}/owner?draft=` `{ owner | null }`, `GET|PUT /api/dashboards/{id}/approval-flow?draft=` (table flow body; `[]` = any Approver). Changes to owner/flow are decided by the flow in force now. A table tab's changes use the table's flow
- `GET /api/design-drafts?mine=1|waiting=1` → open drafts (summaries with `target { kind, name, slug, icon, dashboard_id }`, `changes`, `step_name`, `can_decide`); `GET /api/design-drafts/{id}` → `{ draft, target, steps, decisions, can_decide, decide_blocker, waiting_on, changes: [{ element: chart|note|order|name|description|owner|flow, key, name, action: add|change|remove, before, after }] }`
- `POST /api/design-drafts/{id}/submit` `{ note? }` (author; 409 `NO_CHANGES`, or a step with nobody but the author), `/approve` `{ comment? }`, `/reject` `{ comment }` (required, back to `draft` with `reject_comment`), `/discard` (author, not in review). Same decider rules as records (author never decides; approvals count per submit round). The last approval publishes: 409 `DRAFT_STALE` if the target's version moved since the draft opened; charts applied by `source_chart_id`, note versions saved as the author's, one `design_audit` row per change (proposed_by, approved_by), version bumped, outbox `DESIGN_SUBMITTED|PUBLISHED|REJECTED|DISCARDED` (aggregate `design_draft`)
- Notifications for drafts carry `draft_id` (kinds `approval_waiting`, `approval_progress`, `approved`, `rejected`); the app opens `/design-reviews/{id}`. My work adds `counts.design_waiting` and `design_waiting` (drafts the person can decide)
- With approvals on, deleting a shared dashboard needs an Approver, its owner (or a member of the owning group) or, with no owner, its creator; it writes a `design_audit` remove row
- Table design (target `table`): column add/change/delete (`/fields`), `/windchill-columns`, `PUT .../format-rules`, `PUT .../owner` (table owner; record owners stay direct) and `PUT .../approval-flow` take `?draft=` and need it with approvals on (409 `DRAFT_REQUIRED`). `POST /api/item-types/{slug}/draft` opens the caller's table draft (Windchill tables too, for owner, flow and formatting; their columns stay locked)
- A table draft keeps its edits as operations in `content.ops`; each edit is checked by replaying all of them on the live table inside a savepoint (same functions as live writes), then rolled back. New columns keep the id the draft gave them. Reads with `?draft=` (`GET /api/item-types/{slug}` adds `draft`, and always `open_draft`; `format-rules`, `owner`, `approval-flow`) replay and roll back; publish replays for real (an edit that no longer applies, e.g. deleting a column that now holds values, refuses the approval with its 409 and leaves the draft in review). Table changes: `element` `field` (before/after `{ name, key, data_type, config, is_required, summary }`), `format_rules`, `owner`, `flow`, or `problem` (the draft no longer applies; submit 409 `DRAFT_PROBLEM`). A flow change is decided by the flow in force now; flow edits still need the Approver role
- `GET /api/design-audit?item_type=<slug>&dashboard=<id>&limit=` → published design changes newest first (default 200, max 500): `{ id, draft_id, target_kind, target_name, type_slug, dashboard_id, element, element_key, element_name, action, before, after, proposed_by, approved_by, published_at }`; Activity has a "Design changes" view (`?log=design`)

### Scheduled reports (shared dashboards)
- `GET|POST /api/dashboards/{id}/schedules` `{ name, frequency: daily|weekdays|weekly|monthly, time_of_day: "HH:MM", weekday? (1 = Mon, weekly), day_of_month? (1..28, monthly), timezone (IANA), filters?, recipients? (emails, max 20), enabled? }`; `PATCH|DELETE .../schedules/{sid}`; `POST .../schedules/{sid}/run` takes it now; 409 a name the dashboard already uses or more than 20; 422 details keyed by field
- `next_run_at` is worked out in Postgres from the local time and zone (daylight saving safe); the scheduler (`reports::spawn_scheduler`, every minute) claims due schedules with `FOR UPDATE SKIP LOCKED`, missed runs collapse into one, a failure is kept in `last_error` and the schedule moves on
- Each run keeps a snapshot (`report_snapshots.content` = the dashboard response with every chart's data); `GET|POST /api/dashboards/{id}/snapshots` (POST `{ filters?, timezone? }` keeps one by hand), `GET|DELETE /api/snapshots/{id}`; newest 60 per dashboard are kept; deleting a schedule keeps its snapshots, deleting the dashboard removes them
- Delivery is `off`: no mail setup yet, so recipients are stored and the schedule's owner gets a `report_ready` notification (`snapshot_id`, `dashboard_id`); the app opens it at `/dashboards/{id}/reports/{snapshot_id}`
- Outbox events `REPORT_SCHEDULE_CREATED|CHANGED|DELETED`, `REPORT_SNAPSHOT_TAKEN` (with recipients, for a future mailer), `REPORT_SNAPSHOT_DELETED`; no audit rows (they change no records)

### Date columns
- `data_type: "date"`; stored as `"YYYY-MM-DD"`; the API and import accept ISO (time dropped), day-first `D/M/YYYY` / `D.M.YYYY`, `D Mon YYYY`, `D-Mon-YYYY`; import guesses `date` when every cell parses

### Calculated columns
- `data_type: "formula"`, config `{ expression, unit? }`; the server saves `expression` with column keys and `refs` (keys used); 422 under `expression` for bad syntax or columns that aren't number/unit_number/date on the same table
- Expression: `+ - * /`, brackets, numbers, `key` or `[Column Name]`, `round(x[, places])`, `abs`, `min`, `max`, `today()`; dates count as days; blank input or divide by zero = blank
- Worked out on read (hydrated like a lookup, `{ value, unit }` when a unit is set), never stored; cannot be set, required, or imported; a column a formula uses cannot be deleted (409)

### Baselines
- `POST /api/item-types/{slug}/baselines` `{ name, description?, item_ids? }` → summary; no `item_ids` = whole table at latest revisions (`scope: table`), else those records (`scope: selection`); 422 for empty name/ids or ids from another table, 409 for a name the table already uses (case-insensitive)
- `POST /api/baselines` `{ name, description?, tables: [slug] }` → several whole tables (`scope: tables`, `type_*` null); one table = an ordinary `table` baseline; 422 no/unknown tables, 409 a name another multi-table baseline uses
- `GET /api/baselines?type=<slug>` → summaries newest first (with `type`, those that include that table): `{ id, name, description, scope, type_slug, type_name, type_icon, tables: [{ slug, name, icon, record_count }], record_count, created_by, created_at }`
- `GET /api/baselines/{id}` → summary + `columns: [{ slug, fields }]` + `entries: [{ item_id, type_slug, item_code, revision, lifecycle_state, label, properties, links }]`
- `GET /api/baselines/{id}/compare` → `{ baseline, counts: { changed, added, removed, unchanged }, tables: [{ slug, name, icon, counts }], rows: [{ type_slug, type_name, item_code, label, status, baseline, current, changes }] }`; rows grouped by table (by name); each record against its latest revision; `added` for `table` and `tables` scope
- Saving writes one `BASELINE` audit row per record (comment = baseline name) and one `BASELINE_CREATED` outbox event

### Approvals, approval flows, notifications
- `POST /api/items/{id}/submit` `{ note? }` → opens an approval request with a copy of the table's flow; 409 with suspect links or when a step has nobody but the submitter
- `POST /api/items/{id}/approve` `{ comment? }` → approves the current step; the last step releases (APPROVE), earlier ones write `APPROVE_STEP`; 403 when the actor isn't a decider of the step, already approved it, or submitted it
- `POST /api/items/{id}/reject` `{ comment }` → any decider of the current step; ends the request, record back to Draft
- `GET /api/approvals` → pending, oldest first, with `step_number, step_count, step_name, waiting_on, can_decide` (for the acting user)
- `GET /api/items/{id}/approval` → `{ item, type_slug, type_name, requests (newest first, steps with status/approvers/decisions), can_decide, decide_blocker, diff: { against, changes, column_count } }`; `against` = previous revision, null for a first revision
- `GET /api/approval-flows`, `GET|PUT /api/item-types/{slug}/approval-flow` `{ steps: [{ name, rule: any|all, approver_ids }] }`; PUT approvers only, max 6 steps, `all` needs 2+ named approvers, empty `approver_ids` = anyone with the Approver role, `[]` steps = default flow (one step, any approver)
- `GET /api/notifications?limit=30` → `{ unread_count, notifications: [{ id, kind, title, body, actor_name, item_id, type_slug, created_at, read_at }] }`; kinds `approval_waiting`, `approval_progress`, `approved`, `rejected`, `suspect`; `POST /api/notifications/{id}/read`, `POST /api/notifications/read-all`

### File attachments (per revision)
- `GET /api/items/{id}/attachments` → `[{ id, item_id, filename, content_type, preview: image|pdf|text|none, size_bytes, sha256, uploaded_by, uploaded_by_id, uploaded_at }]` oldest first
- `POST /api/items/{id}/attachments` (multipart `file`) → the attachment; Draft only (409 `RECORD_LOCKED` otherwise, and on Windchill tables); 422 under `file` for types off the allow-list (pdf, png, jpg/jpeg, gif, webp, txt, log, csv, xlsx, xls, docx, doc, pptx, step/stp) or contents that don't match the extension; 413 over 25 MB; 409 past 100 files
- `GET /api/attachments/{id}/content` → the bytes, always `Content-Disposition: attachment`, `nosniff`, `CSP: default-src 'none'; sandbox`; the browser previews from a fetched blob
- `DELETE /api/attachments/{id}` → 204; Draft only
- Writes `ATTACH`/`DETACH` audit rows (`field_key` `attachments`, value `{ attachment_id, filename, size_bytes, sha256 }`) and `ATTACHMENT_ADDED`/`ATTACHMENT_REMOVED` outbox events; revise copies the files onto the new Draft
- Bytes live in `attachment_blobs` (one row per distinct SHA-256), so pg_dump backups and restore carry them; route body limit 25 MB + framing, 120 s timeout, nginx 26 MB

### Links
- `POST /api/links/{id}/clear-suspect` → clear suspect flag on link
- `GET /api/graph?focus=<id>&depth=1..6` → relationship map `{ focus, depth, tables, nodes: [{ id, item_code, revision, label, lifecycle_state, type_slug, distance, suspect_links }], edges: [{ id, source, target, field_key, field_name, is_suspect, pinned_target_revision }], suspect_count, truncated }`; nodes are latest revisions, a link to an older revision lands on its record's latest; no `focus` = every record (max 600), with `focus` = records within `depth` links either way (default 2); 400 bad depth, 404 unknown focus

### Impact (read only; `/impact` in the app)
- `GET /api/impact?focus=<id>|change_notice=<number>&depth=1..10` (default 6) → `{ source: { kind: record|change_notice, number, record }, changed, records, tables: [{ slug, name, icon, is_external, count }], counts: { total, released, in_review, draft, suspect, by_distance }, depth, truncated }`
- Walks links backwards (records that link to the change, then records that link to those, …), breadth first over latest revisions; a link pinned to an older revision still counts. Each record: `distance`, `via` (the link it holds onto a record one hop nearer: `target_id, target_code, field_name, is_suspect, pinned_target_revision`), `via_count`, `path` (codes from the change); max 2000 records
- A change notice starts from the Windchill copies whose `change_notice` (latest change notice) is that number, case-insensitive, whether or not the notice itself was copied in; a focus on a copied-in change notice does the same. 400 neither/both or bad depth, 404 unknown record or a number nothing refers to
- `GET /api/impact/change-notices` → `[{ number, name, record_id, changed_count, changed: [{ code, name }] (first 3) }]`, newest number first

### Windchill (read-only; off unless `WINDCHILL_URL` is set)
- Env: `WINDCHILL_URL` (…/Windchill), `WINDCHILL_USER`, `WINDCHILL_PASSWORD` (both required with the URL), optional `WINDCHILL_LINK_URL`, `WINDCHILL_ODATA_PATH` (default `servlet/odata`), `WINDCHILL_SYNC_MINUTES` (default 60, 0 = manual only), `WINDCHILL_TIMEOUT_SECS` (default 20); bad values fail startup
- Each Windchill object is a read-only record in table `windchill-parts` | `windchill-documents` | `windchill-change-notices` (`is_external`, `external_source` `windchill:<kind>`, `item_code` = number, `external_id` = Windchill ID, `external_url` = deep link, state Released); columns `name, wc_revision, state, wc_created_by, wc_modified_by, wc_modified, change_notice` (no `change_notice` on change notices). Writes to these tables (edit, revise, submit, import, column changes) = 409 `RECORD_LOCKED`
- `GET /api/windchill/status` → `{ enabled, server, sync_minutes, running, last_run, recent_runs, tables: [{ kind, slug, name, record_count }] }`
- `GET /api/windchill/search?type=part|document|change_notice&q=&limit=` → `[{ kind, number, name, revision, state, url, item_id }]` (live from Windchill; `item_id` set once copied in)
- `POST /api/windchill/resolve` `{ type, number }` → copies one object in (or refreshes it): `{ item_id, created, changes, flagged_links }`; 422 bad number, 404 not in Windchill
- `POST /api/windchill/sync` → 202 `{ run_id }` (background), 409 while one runs; `GET /api/windchill/runs/{id}` → `{ status: running|ok|partial|failed, checked, changed, flagged_links, missing, errors, message, details }`
- Scheduled pulls (whole sets copied in on every sync): `GET|POST /api/windchill/pulls` `{ name, type, number_prefix?, name_contains?, state? (Windchill state key, e.g. RELEASED), max_objects? (1..5000, default 1000), enabled? }`, `PATCH|DELETE /api/windchill/pulls/{id}` (null clears a condition; deleting keeps copied records), `POST /api/windchill/pulls/preview` → `{ count, more, examples }` (live, max 500); 409 a name in use or more than 20 pulls; conditions allow letters, digits, `- _ . / #` (names also spaces and `&`), max 64
- A sync refreshes held objects, then runs each enabled pull: lists the set (`startswith(Number)` and `contains(Name)`, paged 200 at a time), keeps each number's latest version, filters `state` on that version, and copies in objects that are new or whose revision, state or last-modified moved (others cost nothing more); runs report `added`; each pull keeps `last_found`, `last_added`, `last_error`; outbox `WINDCHILL_PULL_CREATED|CHANGED|DELETED`
- `POST /api/item-types/{slug}/windchill-columns` `{ name, type, show: [column keys], allow_multiple? }` → a `record_link` to the Windchill table plus one lookup per `show` key ("{name} {column}")
- A sync that changes `wc_revision` or `state` marks inbound links suspect (`metadata.windchill_change`, MARK_SUSPECT audit with reason `windchill_changed`, suspect notification); hydrated links carry `target_external_url` and `windchill_change`
- Import resolves unknown numbers in a Windchill link column from Windchill (max 500 per file)
- Windchill off: these routes return 409; unreachable/refused: 502 `WINDCHILL_UNAVAILABLE`
- Stand-in: `windchill-mock` service (profile `windchill-mock`, on in `.env.example`), 127.0.0.1:8090, demo page `/Windchill/app/`

### Backups
```bash
docker compose run --rm backup now                         # take one now
docker compose run --rm --entrypoint ls backup -1 /backups # list
scripts/restore.sh <dump-name> [--force]                   # restore (see docs/restore-drill.md)
```

## Error Response Format
```json
{
  "error": {
    "code": "VALIDATION_FAILED",
    "message": "...",
    "details": { "<field_key>": "..." }
  }
}
```

Status codes: 400 (malformed), 401 (`UNAUTHORIZED`, entra mode), 403 (`FORBIDDEN`), 404 (not found), 408 (`TIMEOUT`, over 30 s), 409 (conflict), 413 (`PAYLOAD_TOO_LARGE`, body over 1 MB; import 10 MB via `IMPORT_BODY_LIMIT`; attachments 25 MB via `ATTACHMENT_BODY_LIMIT`), 422 (validation), 429 (`RATE_LIMITED` + `Retry-After`), 500 (`INTERNAL_ERROR`, message always "Internal server error"), 502 (`WINDCHILL_UNAVAILABLE`), 503 (`SERVICE_UNAVAILABLE`, Entra keys unreachable)

## Decisions

| Date | Decision | Rationale |
|------|----------|-----------|
| 2024-12-12 | Use `sqlx::query`/`query_as` runtime queries only, no compile-time macros | Allows Docker build without live database or .sqlx offline cache |
| 2024-12-12 | Generate UUIDv7 in Rust with `Uuid::now_v7()` | PostgreSQL 16 has no native uuidv7() function |
| 2024-12-12 | Axum 0.8 path syntax `{id}` not `:id` | Old syntax panics at startup in Axum 0.8 |
| 2024-12-12 | Use debian:bookworm-slim for runtime | Matches glibc version from rust:1-slim-bookworm builder |
| 2024-12-12 | AG Grid themeQuartz with custom params for dark mode | Matches shadcn dark palette without legacy CSS conflicts |
| 2024-12-12 | Tailwind CSS v4 via @tailwindcss/vite | Simplifies setup, no tailwind.config.js needed |
| 2026-12-12 | Lifecycle is `items.lifecycle_state` (Draft → Released → Obsolete); PATCH edits Drafts in place, new revisions only via `/revise` | Matches invariant 4; one revision per change made revisions meaningless |
| 2026-12-12 | Revisions are plain letters (A, B, …, Z, AA) | Matches integrity tests and common PLM convention |
| 2026-12-12 | Release pins every outbound link to the target's current revision and obsoletes the previous Released revision; revise moves unpinned inbound links to the new Draft and marks them suspect | Pinned links keep released configurations stable while drafts track latest |
| 2026-12-12 | Lookup fields reject table-level dependency cycles (petgraph) | Guarantees lookup resolution terminates |
| 2026-12-12 | Link, pinning, suspect and lookup logic lives in `graph_engine.rs`; route handlers own validation, lifecycle checks and the transaction | Keeps graph rules in one place; engine functions take the caller's transaction so invariant 3 holds |
| 2026-12-12 | Demo identity via `X-Acting-As` header resolved to a `users` row; missing header = Sam Lee, unknown id = 400 | No sign-in in the POC; keeps scripts and old clients working while every write is attributed |
| 2026-12-12 | Optimistic concurrency on PATCH via `expected_updated_at`, compared at microsecond precision; lifecycle lock is checked first | Refuses silent overwrites; a locked record reports the lock reason rather than a conflict |
| 2026-12-12 | `unique` counts latest non-Obsolete revisions and only blocks values a write introduces; writes that check it lock the `item_types` row | Legacy duplicates stay editable; concurrent creates can't both pass |
| 2026-12-12 | Rules can be added over data that breaks them; the field response reports `violations` | Lets teams tighten rules on imported spreadsheets |
| 2026-12-12 | Tables have `id_mode` `auto`/`user`; user IDs match `^[A-Za-z0-9][A-Za-z0-9._/-]{0,63}$` and are unique per table | Teams keep their existing part numbers |
| 2026-12-12 | Multi-record links are one `item_links` row per target with `position`; unique on (source, field, target) | Each link keeps its own pin and suspect flag |
| 2026-12-12 | CI must pass `cargo fmt --check`, `clippy --all-targets -D warnings`, tests, lint, build and both audits | Every change is checked the same way; formatting no longer drifts |
| 2026-12-12 | Frontend formatted by Prettier (`.prettierrc.json`, no semicolons, single quotes, width 100); CI runs `npm run format:check` | Matches the existing style; the frontend gets the same formatting gate as `cargo fmt` |
| 2026-12-12 | `cargo audit` ignores RUSTSEC-2023-0071 (rsa) and RUSTSEC-2026-0459 (libsqlite3-sys) in `backend/.cargo/audit.toml` | Both crates are in Cargo.lock only via sqlx's optional MySQL/SQLite drivers and are never compiled |
| 2026-12-12 | CORS uses `AllowOrigin::list` with the single `ALLOWED_ORIGIN` | `exact` sends the header to every origin; a list omits it for others |
| 2026-12-12 | Backups use a shell scheduler (`BACKUP_SCHEDULE=HH:MM` daily) instead of crond | busybox crond cannot run as a non-root user |
| 2026-12-12 | Restore converts the dump to SQL first, then replaces all user schemas in one psql transaction | A truncated dump or failed restore leaves the existing data untouched |
| 2026-12-12 | Import parses server-side (calamine/csv) and writes each row in its own savepoint; dry run rolls the whole transaction back | Same rules as the API, one bad row never blocks the rest, and the dry run is exactly what a commit would do |
| 2026-12-12 | Empty import cells leave existing values alone when updating | An import never wipes data the sheet simply didn't carry |
| 2026-12-12 | Dashboard charts are rows in `dashboard_charts` (per table, ordered); numbers are worked out on request over current records and the audit log, never stored | Charts can't go stale; no second copy of the data to keep in step |
| 2026-12-12 | Charts are hand-written SVG with the dataviz palette (validated against the dark surface), not a chart library | No new dependency for CI's npm audit; marks, colours and hover follow one spec (superseded below) |
| 2026-12-12 | Dashboards draw with Apache ECharts (Apache-2.0, tree-shaken core, SVG renderer), keeping the dataviz palette | Replacing basic Tableau use needs stacked bars, trends, scatter, zoom and many more forms; ECharts is free with no paid tier, unlike AG Charts Enterprise |
| 2026-12-12 | Chart numbers come from `routes/dashboards/engine.rs` over current records in memory (columns loaded once per request), not SQL per chart or a separate analytics store | Same rules for every chart kind and filter; fine at POC scale (thousands of records); materialized views or DuckDB only if real data is slow |
| 2026-12-12 | Charts follow links by column path (`link.col`, max 3 hops) and calculated columns are `formula` fields evaluated on read | Covers Tableau-style joins and calculated fields without a second data store or stored values that can go stale |
| 2026-12-12 | Drill-down is client state over the preview endpoint (narrow to a bar, regroup by another column), not saved | Exploring shouldn't change the shared dashboard; saving a drilled view is a later step |
| 2026-12-12 | Shared dashboards reuse `dashboard_charts` (new nullable `dashboard_id`); each chart keeps its own table | One chart engine and builder for both; a programme view mixes tables without cross-table joins in the engine |
| 2026-12-12 | Export happens in the browser: PNG from the chart's SVG, CSV from the chart data, PDF via the print dialog | No server-side renderer or PDF library to run or audit; what you export is exactly what you see |
| 2026-12-12 | Date columns are a field type storing ISO text in `properties`; input is read day-first for slash dates | Charts need real dates; day-first is a guess at the team's habit, ISO always works |
| 2026-12-12 | Dashboard filters live in the page URL, not on the server | A filtered view can be shared as a link; nothing to store or audit |
| 2026-12-12 | Demo seeder drives the API in-process (`seed.rs`), then spreads history over the past days | Seeded data passes every rule and carries real audit rows from all four users |
| 2026-12-12 | Baselines copy each record's values and links into `baseline_items`; revision compare reads the revision rows live | Drafts are edited in place, so a baseline must keep its own copy; released revisions never change |
| 2026-12-12 | Relationship map is a hand-written force layout in SVG (`lib/graphLayout.ts`), not a graph library; suspect links are amber, so table colours skip the amber palette slot | No new dependency for npm audit; amber already means suspect everywhere else in the app |
| 2026-12-12 | A baseline compares each record with its latest revision now; a new revision with identical values still counts as changed | "What moved since the review" includes re-revised parts even when nothing in them differs |
| 2026-12-12 | Approval flows are ordered `approval_steps` per table; submit copies them into `approval_requests.steps` | Editing a flow never changes an approval already in progress |
| 2026-12-12 | A step's deciders are its named users (any role) or every Approver; the submitter is always left out, and submit is refused if a step would have nobody | Keeps "nobody approves their own work" while letting teams name an engineer for one step |
| 2026-12-12 | Notifications are rows written in the same transaction as the action; acting on an approval marks its waiting notifications read | No queue or email in the POC; the bell can't show work that's already done |
| 2026-12-12 | Suspect-link notifications go to whoever created the revision holding the link | There is no owner field yet; the creator is the closest stand-in |
| 2026-12-12 | Sign-in mode via `AUTH_MODE` (`demo` default, `entra`); bad Entra settings fail startup | IT registers the app later; the demo keeps working until then and a typo can't leave the app open |
| 2026-12-12 | Entra: one SPA app registration exposing `access_as_user`, auth code + PKCE in the browser (oidc-client-ts), no client secret | Simplest registration for IT; nothing secret to store or rotate |
| 2026-12-12 | API checks tokens itself (jsonwebtoken + JWKS via reqwest, aws-lc-rs backend), requires the `scp` scope so ID tokens are refused, accepts v1 and v2 issuers/audiences | No auth proxy to run; works whichever token version IT leaves set |
| 2026-12-12 | Excel-style grid (range selection, fill handle, undo/redo, Ctrl+arrows, status bar, copy) is built on AG Grid Community in `components/grid/`, not Enterprise | No licence needed for the POC; Enterprise's cell selection, fill handle, clipboard, undo and status bar would replace most of `useCellRange`/`useCellHistory` |
| 2026-12-12 | Undo/redo replays the person's own grid edits through the normal PATCH/bulk endpoints, and refuses a step when a cell no longer holds the value it expects | Locks, column rules, edit conflicts and the audit trail apply to undo too; it never overwrites someone else's later change |
| 2026-12-12 | Group by with subtotals, find and replace and .xlsx export are built on AG Grid Community in the browser: group rows are synthetic rows kept in place by `postSortRows`, find/replace writes through the same undoable bulk PATCH as paste | Enterprise row grouping and Excel export would need a licence; edits keep column rules, locks, conflicts, audit and undo |
| 2026-12-12 | Excel export is a small hand-written XLSX writer (`lib/xlsx.ts`, stored zip) of what the grid shows, with rule colours, group rows, subtotals, units and frozen columns | No new dependency for CI's npm audit; the file matches what's on screen |
| 2026-12-12 | Conditional formatting rules are one shared list per table (`format_rules`), not per person | The team agrees once what red means; saved views stay personal |
| 2026-12-12 | Rollups are lookups with an `aggregate`, worked out on read like other lookups | One mechanism for "values from linked records"; can't go stale and reuses the cycle check |
| 2026-12-13 | Owners are one person or one group on the table (default) and optionally on the record; effective owner = record → table → revision creator | Teams own whole tables; a row can be handed to someone else; nothing is ever ownerless |
| 2026-12-13 | Groups are managed in the app (`groups`, `group_members`), not Entra groups | Works in demo mode and before IT turns sign-in on; can be linked to Entra groups later |
| 2026-12-13 | Owner changes are metadata: allowed in any lifecycle state, don't bump `updated_at`, audited as `SET_OWNER` | Handing over a Released record shouldn't need a revision or cause edit conflicts in open grids |
| 2026-12-13 | Commentary blocks are `dashboard_charts` rows of kind `note` whose values are worked out on read by the chart engine; RAG colour comes from rules people set, evaluated on read; each save keeps a text version | Reuses ordering, shared dashboards, reports and export; numbers in the text can't go stale; who wrote which words is kept |
| 2026-12-13 | Dashboard changes are made in a draft (copies of the chart rows tagged `draft_id`), reviewed through the target's approval flow and published as one batch with `design_audit` rows; `DESIGN_APPROVALS` switches enforcement, tests and the seeder run with it off | Execs see only reviewed dashboards; reusing chart rows keeps the builder, engine and commentary unchanged in a draft; one publish keeps the change atomic |
| 2026-12-13 | Table design drafts store the author's edits as operations replayed on live inside a savepoint (to check, read, diff and publish) rather than a copy of the desired design | Every edit runs through the same validation and write code as before, so a draft can't hold a design the live table would refuse; nothing to keep in step when column rules change |
| 2026-12-13 | Group approval steps read group membership when deciding, while the step list is still copied at submit | Someone who leaves a team stops being asked; flow edits still never touch requests in progress |
| 2026-12-12 | Saved views are personal settings (`saved_views`), with no audit or outbox rows; the last view used per table is remembered in the browser | They change how one person sees data, not the data; nothing for Windchill sync |
| 2026-12-12 | Entra users matched by `oid`, created on first sign-in; role from app roles (`PLM.Engineer`/`PLM.Approver`) on every request | IT stays the source of truth for roles; no user admin screen needed |
| 2026-12-12 | Multi-table baselines list their tables in `baseline_tables` and have no owning `item_type_id`; single-table baselines keep theirs | Existing per-table name uniqueness and API stay as they were; a product baseline reports records added to any of its tables |
| 2026-12-12 | Windchill objects are mirrored as read-only records in per-kind Windchill tables; app records refer to them with ordinary `record_link` columns | Lookups, dashboards, baselines, the map and suspect links work on Windchill data unchanged; invariant 2 holds |
| 2026-12-12 | Windchill sync is read-only (GET via WRS OData, basic auth service account), scheduled plus on demand, one run at a time via `windchill_sync_lease` | Windchill stays the master; no write access to request from IT |
| 2026-12-12 | A Windchill revision or state change marks inbound links suspect through `graph_engine::mark_suspect_for_external_change`; other field changes only update the copy | Reuses the existing review/clear flow; name or owner edits don't need engineering review |
| 2026-12-12 | Sync writes are attributed to a "Windchill sync" system actor (`changed_by_id` NULL) | Every change still has an audit row without inventing a user |
| 2026-12-12 | Shared dashboard filters apply per chart by column key: a chart whose table has the column (or link path) is narrowed, others say "Not narrowed by …" | Like Tableau's related-field filters without cross-table joins; `lifecycle_state` and same-named columns narrow every table at once |
| 2026-12-12 | Scheduled reports keep a JSON snapshot of the dashboard response in the app; email is a pluggable step left off until IT gives SMTP or Graph details | Reports up the chain without slide packs; a kept report never changes, so this week can be compared with last; no mail credentials to hold yet |
| 2026-12-12 | Impact follows links backwards from the change (who depends on it), not both ways like the map; a change notice's scope is the Windchill copies whose latest change notice it is | A record's own links are what it uses, not what a change to it breaks; the sync already keeps `change_notice`, so no extra Windchill calls or stored copy |
| 2026-12-13 | "Over time" (`history`) charts rebuild each day's values from the audit log on request instead of storing daily snapshots | Works back to the first record with no nightly job, can't drift from the audit trail, and Windchill copies chart over time because every sync change is already an audit row |
| 2026-12-13 | Scheduled Windchill pulls live in the database (`windchill_pulls`), set up in the app; state is matched on each number's latest version in the app, not in the OData filter | Engineers add a set without an IT change; an OData `State` filter would pick older released iterations of parts now in work |
| 2026-12-12 | Windchill is off unless `WINDCHILL_URL` is set; bad settings fail startup; the stand-in mock is a separate binary in the API image under a compose profile | Same pattern as `AUTH_MODE`; demos and CI exercise the real client code path |
| 2026-12-13 | Hydration loads links, link targets, lookup chains and owner names for all requested records at once (`graph_engine::GraphCache`), then works lookups out in memory | The grid ran several queries per record (2,460 parts took 2.3 s); batched it takes about 0.06 s with identical output |
| 2026-12-13 | Demo data is seeded only with `SEED_DEMO=true` (on in `.env.example`) | A first real deploy must not start with the HX-200 demo records; the demo still works from a copied `.env` |
| 2026-12-13 | Rate limits are in-memory token buckets per person on live Windchill calls and imports only, not a proxy or Redis | One API process in the POC; these are the routes that cost Windchill or seconds of CPU; other routes are cheap |
| 2026-12-13 | The API shuts down gracefully on SIGTERM/Ctrl+C (`stop_grace_period: 60s` in Compose) | A redeploy no longer cuts saves or imports off mid-transaction |
| 2026-12-12 | Attachment bytes are stored in Postgres (`attachment_blobs`, deduplicated by SHA-256), not on a volume or object store | Backups, restore and the restore drill carry files with no extra step; an upload commits with its audit row; fine at POC sizes (25 MB cap), move to object storage if files grow large |
| 2026-12-12 | Attachments belong to a revision and follow its lock: only Drafts change; revise copies them | Keeps invariant 4: a released revision's files are as fixed as its values |
| 2026-12-12 | File type comes from an extension allow-list checked against the file's magic bytes; downloads are always `attachment` + sandbox CSP and previews use fetched blobs | No HTML/SVG/script can run in the app's origin, and previews work with Entra bearer tokens |
