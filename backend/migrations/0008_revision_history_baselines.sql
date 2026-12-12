-- ============================================================================
-- Revision history compare and baselines
-- Revision compare reads existing rows (one items row per revision); only
-- baselines need storage.
-- ============================================================================

-- A named, frozen snapshot of a set of records at the revisions they had then
CREATE TABLE baselines (
    id UUID PRIMARY KEY,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description TEXT NULL,
    -- 'table': every record in the table; 'selection': the records picked
    -- (a filtered grid). Only 'table' baselines report records added since.
    scope TEXT NOT NULL CHECK (scope IN ('table', 'selection')),
    created_by TEXT NOT NULL,
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX baselines_type_name_unique ON baselines (item_type_id, lower(btrim(name)));

-- One row per record: which revision it was, plus a copy of its values and
-- links, because Draft revisions are edited in place after the baseline.
CREATE TABLE baseline_items (
    baseline_id UUID NOT NULL REFERENCES baselines(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    item_code TEXT NOT NULL,
    revision TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    label TEXT NOT NULL,
    properties JSONB NOT NULL,
    links JSONB NOT NULL,
    PRIMARY KEY (baseline_id, item_id)
);

CREATE INDEX baseline_items_item_idx ON baseline_items (item_id);

-- BASELINE joins the audit actions (full list so far)
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE',
                      'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT', 'SUBMIT', 'APPROVE', 'REJECT',
                      'IMPORT', 'BASELINE'));

ALTER TABLE outbox_events DROP CONSTRAINT outbox_events_aggregate_type_check;
ALTER TABLE outbox_events ADD CONSTRAINT outbox_events_aggregate_type_check
    CHECK (aggregate_type IN ('item', 'item_link', 'item_type', 'baseline'));
