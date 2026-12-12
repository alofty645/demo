-- ============================================================================
-- Shared dashboards: a named page of charts drawn from any tables.
-- Each chart still belongs to one table (item_type_id), whose records it
-- counts; dashboard_id NULL means the chart sits on that table's own Dashboard tab.
-- ============================================================================

CREATE TABLE dashboards (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT NULL CHECK (description IS NULL OR length(description) <= 500),
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX dashboards_name_key ON dashboards (lower(name));

ALTER TABLE dashboard_charts
    ADD COLUMN dashboard_id UUID NULL REFERENCES dashboards(id) ON DELETE CASCADE;

CREATE INDEX dashboard_charts_dashboard_idx ON dashboard_charts (dashboard_id, position);

-- Outbox events for shared dashboards
ALTER TABLE outbox_events DROP CONSTRAINT outbox_events_aggregate_type_check;
ALTER TABLE outbox_events ADD CONSTRAINT outbox_events_aggregate_type_check
    CHECK (aggregate_type IN ('item', 'item_link', 'item_type', 'baseline', 'dashboard'));
