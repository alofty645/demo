-- ============================================================================
-- Saved grid views: each person's named layouts of a table (column order,
-- widths, hidden and frozen columns, sorts and filters). Personal settings,
-- not product data, so nothing here is audited or sent to the outbox.
-- ============================================================================

CREATE TABLE saved_views (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    -- The grid's layout as the browser saved it; opaque to the server
    state JSONB NOT NULL DEFAULT '{}',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX saved_views_name_idx ON saved_views (user_id, item_type_id, lower(name));
