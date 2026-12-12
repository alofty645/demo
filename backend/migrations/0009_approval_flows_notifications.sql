-- ============================================================================
-- Configurable approval flows per table, approval requests with step-by-step
-- decisions, and in-app notifications.
-- ============================================================================

-- A table's approval flow: ordered steps. A table with no rows here uses the
-- default flow (one step, any user with the Approver role).
CREATE TABLE approval_steps (
    id UUID PRIMARY KEY,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    position INT NOT NULL,
    name TEXT NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    -- 'any': one approval completes the step; 'all': every named approver
    rule TEXT NOT NULL CHECK (rule IN ('any', 'all')),
    -- Named approvers; empty = anyone with the Approver role
    approver_ids UUID[] NOT NULL DEFAULT '{}',
    UNIQUE (item_type_id, position)
);

ALTER TABLE item_types ADD COLUMN approval_flow_updated_at TIMESTAMPTZ NULL;
ALTER TABLE item_types ADD COLUMN approval_flow_updated_by TEXT NULL;

-- One submission of one revision. The flow's steps are copied in at submit
-- time, so editing a flow never changes a request already in progress.
CREATE TABLE approval_requests (
    id UUID PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected')),
    steps JSONB NOT NULL,
    current_step INT NOT NULL DEFAULT 0,
    submitted_by TEXT NOT NULL,
    submitted_by_id UUID NULL REFERENCES users(id),
    submitted_at TIMESTAMPTZ NOT NULL,
    note TEXT NULL,
    closed_at TIMESTAMPTZ NULL
);

CREATE INDEX approval_requests_item_idx ON approval_requests (item_id, submitted_at DESC);
CREATE UNIQUE INDEX approval_requests_one_pending ON approval_requests (item_id) WHERE status = 'pending';

CREATE TABLE approval_decisions (
    id UUID PRIMARY KEY,
    request_id UUID NOT NULL REFERENCES approval_requests(id) ON DELETE CASCADE,
    step INT NOT NULL,
    user_id UUID NOT NULL REFERENCES users(id),
    user_name TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('approve', 'reject')),
    comment TEXT NULL,
    decided_at TIMESTAMPTZ NOT NULL,
    UNIQUE (request_id, step, user_id)
);

-- In-app notifications, one row per recipient
CREATE TABLE notifications (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('approval_waiting', 'approval_progress', 'approved',
                                       'rejected', 'suspect')),
    item_id UUID NULL REFERENCES items(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    body TEXT NULL,
    actor_name TEXT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    read_at TIMESTAMPTZ NULL
);

CREATE INDEX notifications_user_idx ON notifications (user_id, created_at DESC, id DESC);
CREATE INDEX notifications_unread_idx ON notifications (user_id) WHERE read_at IS NULL;

-- APPROVE_STEP joins the audit actions (full list so far): one step of a
-- multi-step flow approved, the record still In Review
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE',
                      'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT', 'SUBMIT', 'APPROVE', 'REJECT',
                      'IMPORT', 'BASELINE', 'APPROVE_STEP'));

-- Records already In Review get a request on the default flow
INSERT INTO approval_requests (id, item_id, status, steps, current_step, submitted_by,
                               submitted_by_id, submitted_at, note)
SELECT gen_random_uuid(), i.id, 'pending',
       '[{"name": "Approval", "rule": "any", "approver_ids": []}]'::jsonb, 0,
       COALESCE(s.changed_by, i.created_by), s.changed_by_id,
       COALESCE(s.changed_at, i.updated_at), s.comment
FROM items i
LEFT JOIN LATERAL (
    SELECT changed_by, changed_by_id, changed_at, comment FROM audit_logs
    WHERE item_id = i.id AND action = 'SUBMIT'
    ORDER BY changed_at DESC, id DESC LIMIT 1
) s ON true
WHERE i.lifecycle_state = 'InReview';
