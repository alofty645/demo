-- Changes to dashboards (and later table design) are made in a draft,
-- reviewed through an approval flow, then published as one batch.

ALTER TABLE item_types ADD COLUMN design_version INT NOT NULL DEFAULT 0;
ALTER TABLE item_types ADD COLUMN dashboard_version INT NOT NULL DEFAULT 0;
ALTER TABLE dashboards ADD COLUMN design_version INT NOT NULL DEFAULT 0;
ALTER TABLE dashboards ADD COLUMN owner_user_id UUID NULL REFERENCES users(id);
ALTER TABLE dashboards ADD COLUMN owner_group_id UUID NULL REFERENCES groups(id);
ALTER TABLE dashboards ADD CONSTRAINT dashboards_one_owner
    CHECK (num_nonnulls(owner_user_id, owner_group_id) <= 1);

CREATE TABLE design_drafts (
    id UUID PRIMARY KEY,
    -- 'table': a table's columns, rules, owner and flow; 'table_dashboard': a
    -- table's own Dashboard tab; 'dashboard': a shared dashboard
    target_kind TEXT NOT NULL CHECK (target_kind IN ('table', 'table_dashboard', 'dashboard')),
    item_type_id UUID NULL REFERENCES item_types(id) ON DELETE CASCADE,
    dashboard_id UUID NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    -- The target's version when the draft opened; publish refuses a stale base
    base_version INT NOT NULL,
    -- Draft settings that are not chart rows (name, description, owner, flow, fields)
    content JSONB NOT NULL DEFAULT '{}',
    state TEXT NOT NULL CHECK (state IN ('draft', 'in_review', 'published', 'discarded')),
    -- Copy of the approval flow taken at submit
    steps JSONB NULL,
    current_step INT NOT NULL DEFAULT 0,
    note TEXT NULL,
    reject_comment TEXT NULL,
    rejected_by TEXT NULL,
    created_by TEXT NOT NULL,
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    submitted_at TIMESTAMPTZ NULL,
    closed_at TIMESTAMPTZ NULL,
    CHECK (
        (target_kind = 'dashboard' AND dashboard_id IS NOT NULL AND item_type_id IS NULL)
        OR (target_kind <> 'dashboard' AND item_type_id IS NOT NULL AND dashboard_id IS NULL)
    )
);

-- One open draft per target
CREATE UNIQUE INDEX design_drafts_one_open ON design_drafts
    (target_kind, COALESCE(item_type_id, dashboard_id)) WHERE state IN ('draft', 'in_review');
CREATE INDEX design_drafts_state_idx ON design_drafts (state, submitted_at);

CREATE TABLE design_decisions (
    id UUID PRIMARY KEY,
    draft_id UUID NOT NULL REFERENCES design_drafts(id) ON DELETE CASCADE,
    step INT NOT NULL,
    user_id UUID NOT NULL REFERENCES users(id),
    decision TEXT NOT NULL CHECK (decision IN ('approve', 'reject')),
    comment TEXT NULL,
    decided_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX design_decisions_draft_idx ON design_decisions (draft_id, step);

-- Who proposed and who approved each published design change
CREATE TABLE design_audit (
    id UUID PRIMARY KEY,
    draft_id UUID NULL REFERENCES design_drafts(id) ON DELETE SET NULL,
    target_kind TEXT NOT NULL,
    item_type_id UUID NULL REFERENCES item_types(id) ON DELETE SET NULL,
    dashboard_id UUID NULL REFERENCES dashboards(id) ON DELETE SET NULL,
    target_name TEXT NOT NULL,
    element TEXT NOT NULL,
    element_key TEXT NULL,
    element_name TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('add', 'change', 'remove')),
    before JSONB NULL,
    after JSONB NULL,
    proposed_by TEXT NOT NULL,
    proposed_by_id UUID NULL REFERENCES users(id),
    approved_by TEXT NOT NULL,
    approved_by_id UUID NULL REFERENCES users(id),
    published_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX design_audit_time_idx ON design_audit (published_at DESC);
CREATE INDEX design_audit_type_idx ON design_audit (item_type_id, published_at DESC);
CREATE INDEX design_audit_dashboard_idx ON design_audit (dashboard_id, published_at DESC);

-- Draft charts are ordinary chart rows tagged with their draft; each keeps the
-- live chart it copies (NULL for a chart the draft adds)
ALTER TABLE dashboard_charts
    ADD COLUMN draft_id UUID NULL REFERENCES design_drafts(id) ON DELETE CASCADE;
ALTER TABLE dashboard_charts ADD COLUMN source_chart_id UUID NULL;
CREATE INDEX dashboard_charts_draft_idx ON dashboard_charts (draft_id) WHERE draft_id IS NOT NULL;

-- Shared dashboards get their own approval flow (same shape as a table's)
CREATE TABLE dashboard_approval_steps (
    id UUID PRIMARY KEY,
    dashboard_id UUID NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    position INT NOT NULL,
    name TEXT NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    rule TEXT NOT NULL CHECK (rule IN ('any', 'all')),
    approver_ids UUID[] NOT NULL DEFAULT '{}',
    group_ids UUID[] NOT NULL DEFAULT '{}',
    UNIQUE (dashboard_id, position)
);

-- Design review notifications point at the draft
ALTER TABLE notifications ADD COLUMN draft_id UUID NULL REFERENCES design_drafts(id) ON DELETE CASCADE;

ALTER TABLE outbox_events DROP CONSTRAINT outbox_events_aggregate_type_check;
ALTER TABLE outbox_events ADD CONSTRAINT outbox_events_aggregate_type_check
    CHECK (aggregate_type IN ('item', 'item_link', 'item_type', 'baseline', 'dashboard', 'group',
                              'design_draft'));
