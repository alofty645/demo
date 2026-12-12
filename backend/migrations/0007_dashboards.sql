-- ============================================================================
-- Per-table dashboards: each table keeps its own list of saved charts
-- ============================================================================

CREATE TABLE dashboard_charts (
    id UUID PRIMARY KEY,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 120),
    -- bar / pie: a count (or sum / average) per value of one column
    -- line: records created, submitted and released over time, from the audit log
    kind TEXT NOT NULL CHECK (kind IN ('bar', 'pie', 'line')),
    config JSONB NOT NULL DEFAULT '{}',
    position INT NOT NULL,
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX dashboard_charts_type_idx ON dashboard_charts (item_type_id, position);

