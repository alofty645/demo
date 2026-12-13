-- ============================================================================
-- Scheduled Windchill pulls: whole sets of Windchill objects (by number
-- prefix, name and state) copied into the read-only Windchill tables on every
-- sync, so dashboards count everything, not only objects someone linked.
-- Plus the "history" chart kind (values over time, rebuilt from the audit log).
-- ============================================================================

CREATE TABLE windchill_pulls (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    kind TEXT NOT NULL CHECK (kind IN ('part', 'document', 'change_notice')),
    number_prefix TEXT NULL CHECK (number_prefix IS NULL OR length(number_prefix) BETWEEN 1 AND 64),
    name_contains TEXT NULL CHECK (name_contains IS NULL OR length(name_contains) BETWEEN 1 AND 64),
    -- Windchill lifecycle state key, e.g. RELEASED, INWORK
    state TEXT NULL CHECK (state IS NULL OR length(state) BETWEEN 1 AND 64),
    max_objects INT NOT NULL DEFAULT 1000 CHECK (max_objects BETWEEN 1 AND 5000),
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    last_run_at TIMESTAMPTZ NULL,
    last_found INT NULL,
    last_added INT NULL,
    last_error TEXT NULL,
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX windchill_pulls_name_key ON windchill_pulls (lower(name));

-- Objects a sync copied in for the first time
ALTER TABLE windchill_sync_runs ADD COLUMN added INT NOT NULL DEFAULT 0;

ALTER TABLE dashboard_charts DROP CONSTRAINT dashboard_charts_kind_check;
ALTER TABLE dashboard_charts ADD CONSTRAINT dashboard_charts_kind_check
    CHECK (kind IN ('bar', 'pie', 'line', 'table', 'trend', 'scatter', 'kpi', 'history'));
