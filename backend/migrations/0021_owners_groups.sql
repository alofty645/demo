-- ============================================================================
-- Groups of people, table and record owners, and groups as approval steps.
-- ============================================================================

-- A named group of people ("Pump skid mechanical"). Groups can own tables and
-- records and be named in approval steps.
CREATE TABLE groups (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    description TEXT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX groups_name_unique ON groups (lower(name));

CREATE TABLE group_members (
    group_id UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, user_id)
);

CREATE INDEX group_members_user_idx ON group_members (user_id);

-- A table's default owner: one person or one group (or nobody)
ALTER TABLE item_types ADD COLUMN owner_user_id UUID NULL REFERENCES users(id);
ALTER TABLE item_types ADD COLUMN owner_group_id UUID NULL REFERENCES groups(id);
ALTER TABLE item_types ADD CONSTRAINT item_types_one_owner
    CHECK (num_nonnulls(owner_user_id, owner_group_id) <= 1);

-- A record's own owner, overriding its table's; NULL = the table's owner
ALTER TABLE items ADD COLUMN owner_user_id UUID NULL REFERENCES users(id);
ALTER TABLE items ADD COLUMN owner_group_id UUID NULL REFERENCES groups(id);
ALTER TABLE items ADD CONSTRAINT items_one_owner
    CHECK (num_nonnulls(owner_user_id, owner_group_id) <= 1);

CREATE INDEX items_owner_user_idx ON items (owner_user_id) WHERE owner_user_id IS NOT NULL;
CREATE INDEX items_owner_group_idx ON items (owner_group_id) WHERE owner_group_id IS NOT NULL;

-- Approval steps can name groups as well as people
ALTER TABLE approval_steps ADD COLUMN group_ids UUID[] NOT NULL DEFAULT '{}';

-- SET_OWNER joins the audit actions (full list so far, after 0019's attachments)
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE',
                      'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT', 'SUBMIT', 'APPROVE', 'REJECT',
                      'IMPORT', 'BASELINE', 'APPROVE_STEP', 'ATTACH', 'DETACH', 'SET_OWNER'));

-- Group changes go to the outbox like other settings
ALTER TABLE outbox_events DROP CONSTRAINT outbox_events_aggregate_type_check;
ALTER TABLE outbox_events ADD CONSTRAINT outbox_events_aggregate_type_check
    CHECK (aggregate_type IN ('item', 'item_link', 'item_type', 'baseline', 'dashboard', 'group'));
