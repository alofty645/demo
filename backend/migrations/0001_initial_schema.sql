-- Enable pg_trgm extension for text search
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- ============================================================================
-- Item Types (Table Blueprints)
-- ============================================================================
CREATE TABLE item_types (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    slug TEXT NOT NULL UNIQUE,
    code_prefix TEXT NOT NULL UNIQUE,
    description TEXT,
    icon TEXT NOT NULL DEFAULT 'table',
    label_field_key TEXT NULL,
    next_item_number INT NOT NULL DEFAULT 1,
    is_external BOOLEAN NOT NULL DEFAULT FALSE,
    external_source TEXT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    CONSTRAINT code_prefix_format CHECK (code_prefix ~ '^[A-Z][A-Z0-9]{1,9}$')
);

-- ============================================================================
-- Field Definitions (Custom Columns)
-- ============================================================================
CREATE TABLE field_definitions (
    id UUID PRIMARY KEY,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    key TEXT NOT NULL,
    data_type TEXT NOT NULL CHECK (data_type IN ('text', 'number', 'boolean', 'enum', 'unit_number', 'record_link')),
    config JSONB NOT NULL DEFAULT '{}',
    is_required BOOLEAN NOT NULL DEFAULT FALSE,
    display_order INT NOT NULL DEFAULT 0,

    CONSTRAINT field_key_format CHECK (key ~ '^[a-z][a-z0-9_]{0,62}$'),
    CONSTRAINT field_key_not_reserved CHECK (key NOT IN ('id', 'item_code', 'revision', 'links', 'created_at', 'updated_at')),
    UNIQUE (item_type_id, key)
);

-- ============================================================================
-- Items (Universal Record Store - one row per revision)
-- ============================================================================
CREATE TABLE items (
    id UUID PRIMARY KEY,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    item_code TEXT NOT NULL,
    revision TEXT NOT NULL DEFAULT '1.A',
    is_latest BOOLEAN NOT NULL DEFAULT TRUE,
    external_id TEXT NULL,
    external_url TEXT NULL,
    properties JSONB NOT NULL DEFAULT '{}',
    search_text TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL DEFAULT 'engineer',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    UNIQUE (item_type_id, item_code, revision)
);

-- Partial unique index to enforce only one latest revision per item_code
CREATE UNIQUE INDEX items_latest_unique ON items (item_type_id, item_code) WHERE is_latest = TRUE;

-- Index for item_type_id lookups
CREATE INDEX items_item_type_id_idx ON items (item_type_id);

-- GIN index on properties for JSONB queries
CREATE INDEX items_properties_gin_idx ON items USING GIN (properties);

-- GIN trigram index on search_text for fast ILIKE searches
CREATE INDEX items_search_text_trgm_idx ON items USING GIN (search_text gin_trgm_ops);

-- ============================================================================
-- Item Links (First-class Graph Edges)
-- ============================================================================
CREATE TABLE item_links (
    id UUID PRIMARY KEY,
    source_item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    source_field_key TEXT NOT NULL,
    target_item_id UUID NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    pinned_target_revision TEXT NULL,
    is_suspect BOOLEAN NOT NULL DEFAULT FALSE,
    metadata JSONB NOT NULL DEFAULT '{}',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    -- Single-valued links: at most one link per (source item, field)
    UNIQUE (source_item_id, source_field_key)
);

-- Index for source lookups
CREATE INDEX item_links_source_idx ON item_links (source_item_id);

-- Index for target lookups (Where-Used queries)
CREATE INDEX item_links_target_idx ON item_links (target_item_id);

-- ============================================================================
-- Audit Logs (Append-only Cell-level History)
-- ============================================================================
CREATE TABLE audit_logs (
    id UUID PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'CLEAR_SUSPECT', 'MARK_SUSPECT')),
    field_key TEXT NULL,
    old_value JSONB NULL,
    new_value JSONB NULL,
    changed_by TEXT NOT NULL DEFAULT 'engineer',
    changed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Index for item audit trail queries
CREATE INDEX audit_logs_item_changed_idx ON audit_logs (item_id, changed_at);

-- ============================================================================
-- Outbox Events (Transactional Outbox)
-- ============================================================================
CREATE TABLE outbox_events (
    id UUID PRIMARY KEY,
    aggregate_type TEXT NOT NULL CHECK (aggregate_type IN ('item', 'item_link', 'item_type')),
    aggregate_id UUID NOT NULL,
    event_type TEXT NOT NULL,
    payload JSONB NOT NULL,
    published_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Partial index for unpublished events
CREATE INDEX outbox_events_unpublished_idx ON outbox_events (created_at) WHERE published_at IS NULL;
