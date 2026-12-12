# PLM Proof of Concept: Feature Set Design

Date: 2026-12-12 · Owner: Aden · Status: draft for approval

## 1. Intent

Build a proof of concept that convinces **senior executives** to replace engineering
spreadsheets and lists with this platform. The core message:

> Your lists stop being spreadsheets, and the data stays clean because tables link to
> each other instead of people retyping values.

Executives care about three things, in this order of weight for the demo:

1. **Engineering time saved and data quality** compared with spreadsheets (the headline).
2. **Reliability**: data can't be lost, silently overwritten, or quietly changed after release.
3. **Security**: the system is built responsibly, and every change is traceable.

Success: an executive watches a ~15 minute demo and leaves believing the team's lists
can move here, that the data will be cleaner than in Excel, and that nothing about it is
fragile or unsafe.

## 2. Goals, non-goals, anti-goals

**Goals (must-have)**
- Turn an existing spreadsheet into a linked, validated table, with problems flagged
  before anything is saved.
- Prevent bad data on entry: linked pickers instead of typed references, column rules.
- Show data quality as a number executives can see go up.
- One central, filterable activity log covering every change.
- A simple approval flow before records become official.
- Hardening and all reliability items listed in section 5.

**Nice-to-have (only after must-haves are done)**
- Revision compare (Rev A vs Rev B side by side).
- Change impact view (suspect links highlighted across tables).

**Non-goals**
- Real login / single sign-on. Explicitly out for this POC (Aden, 2026-12-12).
- Windchill or any external sync (Phase 2 hooks stay untouched).
- Multi-tenant, fine-grained permissions, mobile layout.

**Anti-goals (would make it a failure even if it works)**
- Looks like a database admin tool rather than "a better spreadsheet": if engineers have
  to think in schemas, the time-saved story fails.
- Anything that loses or corrupts data during the demo, including import.
- Presenting the demo user picker as security. It must be clearly labelled as a stand-in.

## 3. Constraints (from the existing code)

- Stack stays as is: Rust/Axum 0.8 + sqlx runtime queries, PostgreSQL 16, React 18 +
  AG Grid Community 33 + shadcn/ui, Docker Compose. All CLAUDE.md invariants hold
  (no dynamic DDL, links only in `item_links`, every write in one transaction with
  `audit_logs` + `outbox_events`, Released is immutable).
- Links are currently **single-valued** (`UNIQUE (source_item_id, source_field_key)`).
- Column rules today: required, enum options, unit. No unique, range, or pattern rules.
- `audit_logs.changed_by` / `items.created_by` are hard-coded to `'engineer'`.
- No optimistic locking: PATCH overwrites whatever is there.
- No CI. DB credentials are hard-coded in `docker-compose.yml` and the DB port is published.
- AG Grid Community has no clipboard range paste (Enterprise feature), so paste-from-Excel
  must be custom.
- Grid cells for links are read-only today; links are edited in the inspector.

## 4. Approaches considered

**A. Extend the existing app in place (chosen).** Add features to the current backend
routes and the single TableView page, plus a few new pages. Fastest, reuses the working
engine and 13 passing integration tests.

**B. Rebuild the UI around a new "workspace" shell first, then add features.** Nicer
long-term navigation, but spends the first chunk of time on things executives won't
notice, and delays the import and data-quality work that carries the demo.

**C. Lean on a third-party grid upgrade (AG Grid Enterprise) for paste, fill, and Excel
export.** Gets spreadsheet feel cheaply but needs a commercial licence decision that is
out of scope for a POC.

Aden handed over the "how"; A was chosen as Claude's call. Import parsing is done on the
server (Rust `calamine` for .xlsx, `csv` crate for CSV) so that the exact same validation
code runs for import, grid edits, and the API.

## 5. Features

Ordered by build priority. Each one names what the executive should see.

### F1. Demo identity ("acting as" picker) — foundation
- Seeded `users` table: name, job title, role (`Engineer` | `Approver`). Around five people.
- Header dropdown "Acting as: Sam Lee, Design Engineer". Choice is kept in local storage and
  sent as an `X-Acting-As` header; the backend resolves it and rejects unknown ids (400).
- Every write stamps the user into `audit_logs.changed_by` and `items.created_by`.
- Banner text on the picker: "Demo identity, sign-in comes later."
- Needed by F7 (activity log) and F8 (approvals).

### F2. Column rules
- New rule options in field config, all validated by `schema_validator.rs`:
  - `unique: true` (text/number): no two latest-revision records in the table share the value.
  - `min` / `max` (number, unit_number).
  - `pattern` (text): a regex with a human-readable hint, for example part numbers.
- `unique` counts latest revisions in Draft, In Review or Released; Obsolete records are
  ignored. Only a write that *creates* a new duplicate fails; editing other fields of an
  already-duplicated legacy record is allowed. (Claude's call)
- Adding a rule to a column that already has violating data is allowed, but the violations
  are reported (feeds F5), so rules can be introduced to imported legacy data.
- Errors use the existing 422 format with per-field details.

### F3. Linked columns with a picker
- Link cells become editable in the grid: a searchable dropdown of records in the target
  table showing code + label (uses the existing search endpoint, scoped to the type).
- **Multi-valued links**: a link field can be set to "allow multiple" (for example a part
  with several approved suppliers). Requires relaxing the unique constraint to
  `(source_item_id, source_field_key, target_item_id)` and storing a `position`.
  Lookups on a multi-valued link show a comma-joined list in link order. Each link row
  keeps its own pin and suspect flag, so release pinning and revise suspect-marking work
  per link as today. The hydrated `links` value becomes an array for multi-valued fields.
  (Decided by Aden: one-to-many is in.)
- Typed references to non-existent records become impossible by construction.

### F4. Spreadsheet import with a cleanup step
- Upload .xlsx or .csv into an existing table, or create a new table from the file
  (column names and types guessed from the data, editable before creating).
- Column mapping screen: each spreadsheet column → a field, or "ignore".
- Link columns are matched by item code or by the target table's label field
  (case-insensitive, trimmed). Unmatched values are flagged, not created.
- **Dry run first**: `POST /api/item-types/{slug}/import?dry_run=true` returns per-row
  status (ok / error with reasons / duplicate of existing record). Nothing is saved.
  The UI shows counts and a filterable list of problem rows.
- Commit imports only the valid rows, all in one transaction, one `IMPORT` audit entry
  per record plus an import batch id. Problem rows can be downloaded as CSV to fix and
  re-import.
- Option: "update existing records when the identity column matches" (off by default).
  Rows matching a record that is In Review, Released or Obsolete are flagged as errors
  ("create a new revision first"), never silently revised. (Claude's call)
- **Identity = the team's existing numbers** (decided by Aden). Each table has an ID
  setting: `auto` (today's PRT-001 codes) or `user` (the item code is the team's own
  number, required and unique within the table, same character rules as today minus the
  prefix). Imported tables default to `user`; the import mapping picks which spreadsheet
  column is the ID. Link columns and "update existing" both match on this ID.
- Limits: 10 MB file, 20,000 rows.

### F5. Data quality dashboard
- One page, a card per table: record count, and counts of
  missing required values, unique-rule duplicates, range/pattern violations,
  references that could not be matched on import, and links to Obsolete records.
- A single "clean records" percentage per table and overall.
- Each count is a link that opens the table filtered to exactly those rows.
- Computed on request with SQL over latest revisions (fine at POC scale).

### F6. Spreadsheet-like editing and where-used
- Inline edit stays; add keyboard paste of a block copied from Excel (custom handler on
  the grid, validated per cell, applied in one request, all-or-nothing with errors shown).
- Column filter and sort (already partly there), and "Export CSV" (AG Grid Community has
  this).
- Inspector gets a **Where used** section: inbound links grouped by table with counts
  ("Used by 42 parts"), from the existing graph endpoint.

### F7. Central activity log
- New page **Activity** and endpoint `GET /api/activity` with filters: table, record,
  user, action, date range, free text; newest first; paginated (cursor on
  `changed_at, id`); "Export CSV".
- Each row: time, user, action, record code + revision, field, old → new value.
  Clicking a row opens the record at that revision.
- Add an index on `audit_logs (changed_at)` and actions `SUBMIT`, `APPROVE`, `REJECT`,
  `IMPORT`.
- Revision history in the inspector stays as is (nice-to-have improvements in section 6).

### F8. Approval flow
- Lifecycle becomes Draft → **In Review** → Released → Obsolete.
- An engineer clicks **Submit for approval** (optional note). The record locks
  (In Review is not editable, like Released).
- A user with the Approver role sees an **Approvals** inbox (count badge in the sidebar)
  and can **Approve** (runs the existing release logic, including the suspect-link check)
  or **Reject** with a required comment (returns to Draft).
- An approver cannot approve their own submission.
- Submit is refused (409) while the record has suspect links, so they are cleared in Draft.
  If a suspect appears while In Review (an upstream record was revised), Approve returns
  the existing 409; the record stays In Review and the approver rejects it back to Draft
  to fix. (Claude's call)
- The direct Release button is removed from the UI; `POST /release` remains for tests but
  requires the item to be In Review.
- All steps are audited and appear in F7.

### F9. Reliability
- **Released / In Review records visibly locked**: lock icon in the grid, read-only cells,
  tooltip explaining why and offering "Create new revision".
- **Edit conflict protection**: every hydrated item carries `updated_at`; PATCH must send
  it back (`expected_updated_at`). If it changed, respond 409 `EDIT_CONFLICT` with the
  current values; the UI shows "Priya changed this 2 minutes ago" and offers reload.
- **Backup and restore**: a `backup` service in Compose running `pg_dump` on a schedule
  into a mounted volume with retention; `scripts/restore.sh` restores a chosen dump.
  A documented restore drill, shown in the demo.
- **Automated tests on every change**: GitHub Actions workflow in `alofty645/demo` running `cargo fmt --check`,
  `cargo clippy -D warnings`, `cargo test` against a Postgres service, and
  `npm ci && npm run build` + lint. Status badge in README. New integration tests for
  every feature above.

### F10. Hardening
- Secrets out of the repo: credentials from `.env` (with `.env.example`); DB port not
  published outside the Compose network.
- Containers run as non-root; minimal runtime images (already bookworm-slim).
- nginx security headers: CSP, X-Content-Type-Options, Referrer-Policy, frame-ancestors.
- API: request body size limit (import gets its own 10 MB limit), CORS restricted to the
  app origin, timeouts, 500 errors never leak SQL or internals.
- Dependency scanning in CI: `cargo audit` and `npm audit --audit-level=high`; fail on high.
- A one-page `SECURITY.md` stating what is in place and what comes with real login.

### F11. Demo data and script
- Seed a coherent dataset for one product: Suppliers, Parts, Assemblies (linked),
  Requirements, Tests.
- Ship a deliberately messy sample spreadsheet (typos in supplier names, duplicate part
  numbers, missing required values, out-of-range numbers) for the import demo.
- `docs/demo-script.md`: the 15 minute walkthrough, mapped to the three executive themes.

## 6. Nice-to-haves (after F1–F11)
- Revision compare: two revisions side by side with changed fields highlighted.
- Change impact view: from a revised record, a list/graph of every suspect downstream
  record across tables.

## 7. Decided by Aden
- Audience: senior executives; themes security, reliability, time saved over spreadsheets.
- Core purpose: replace lists of data; linked data for data quality.
- No login for now.
- Keep existing part numbers as IDs; allow one-to-many links.
- Audit and revision history centralised with filtering (revision history itself is a
  nice-to-have; the central log is in).
- Approval flows, hardening, and all reliability items are in.

## 8. Claude's calls (check these)
- "Acting as" picker as a stand-in identity.
- Single-step approval with one approver, no self-approval.
- Server-side import parsing with dry run.
- Data quality computed on request rather than stored.
- Build order: foundation, then three parallel workstreams, then import/quality/demo (see `docs/superpowers/plans/2026-12-12-poc-00-overview.md`).
- Requests without an "acting as" header count as Sam Lee, so scripts keep working.

## 9. Left to the builder
- Exact UI layout of new pages within the existing shadcn style.
- Type guessing heuristics for "new table from file".
- Backup schedule and retention numbers.
- How the paste handler maps a pasted block onto columns.

## 10. Answers from Aden (2026-12-12)
- Identity: keep the team's existing numbers as the record ID.
- Links: allow one-to-many.
