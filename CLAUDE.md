# PLM Platform - Phase 1: Custom Table & Graph Data Engine MVP

A graph-native, low-code Product Lifecycle Management platform for engineers to define relational tables, link records across tables, manage revisions, and track downstream change impact ("suspect links").

## Repository Layout

```
├── CLAUDE.md                 # This file - architecture, commands, decisions
├── docker-compose.yml        # Full stack orchestration
├── backend/
│   ├── Cargo.toml
│   ├── Cargo.lock
│   ├── Dockerfile
│   ├── migrations/
│   │   ├── 0001_initial_schema.sql
│   │   ├── 0002_lifecycle_and_lookups.sql
│   │   ├── 0003_users_and_concurrency.sql
│   │   └── 0004_rules_ids_multilinks.sql
│   ├── src/
│   │   ├── main.rs           # Thin entrypoint
│   │   ├── lib.rs            # Router builder, app state
│   │   ├── error.rs          # Error types with IntoResponse
│   │   ├── models.rs         # Domain models with FromRow
│   │   ├── schema_validator.rs # Property validation and column rules
│   │   ├── data_quality.rs   # Unique checks and rule-violation scan
│   │   ├── graph_engine.rs   # Links, lookups, suspect propagation
│   │   ├── audit.rs          # audit_logs / outbox_events row helpers
│   │   ├── actor.rs          # X-Acting-As demo identity extractor
│   │   ├── routes/
│   │   │   ├── mod.rs
│   │   │   ├── health.rs
│   │   │   ├── item_types.rs
│   │   │   ├── items/        # crud, lifecycle, hydrate, links, audit
│   │   │   ├── users.rs
│   │   │   └── search.rs
│   │   └── seed.rs           # Demo data seeder
│   └── tests/
│       └── graph_integrity_tests.rs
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
        │   ├── grid/         # AG Grid configuration
        │   └── dialogs/      # AddColumn, NewTable, etc.
        └── routes/           # Page components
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

# Run tests (requires db container running on port 5433)
docker compose up -d db
DATABASE_URL="postgres://plm:plm@localhost:5433/plm" cargo test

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

# Development server (proxies /api to localhost:8080)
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

### Identity (demo, no sign-in)
- Every request may send `X-Acting-As: <user id>`; missing = Sam Lee, unknown/malformed = 400 `BAD_REQUEST`
- `GET /api/users` → `[{ id, name, title, role }]` (role `Engineer` | `Approver`)

### Health & Search
- `GET /api/health` → `{ status, db }`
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
- `GET /api/items/{id}/audit` → audit trail across all revisions

### Column rules (in `field_definitions.config`)
- `unique` (text, number), `min`/`max` (number, unit_number), `pattern` + `pattern_hint` (text, whole value must match), `allow_multiple` (record_link)
- Links payload: single field → UUID string or null; multi field → array of UUIDs in order. Hydrated `links[key]` is an object for single fields and an array for multi fields; lookups through a multi link join values with ", "

### Links
- `POST /api/links/{id}/clear-suspect` → clear suspect flag on link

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

Status codes: 400 (malformed), 404 (not found), 409 (conflict), 422 (validation), 500 (internal)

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
