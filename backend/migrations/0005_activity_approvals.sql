-- ============================================================================
-- Workstream C: central activity log and approval flow
-- ============================================================================

-- Lifecycle gains InReview: Draft -> InReview -> Released -> Obsolete
ALTER TABLE items DROP CONSTRAINT items_lifecycle_state_check;
ALTER TABLE items ADD CONSTRAINT items_lifecycle_state_check
    CHECK (lifecycle_state IN ('Draft', 'InReview', 'Released', 'Obsolete'));

-- Approval actions (full list so far; D adds IMPORT)
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE',
                      'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT', 'SUBMIT', 'APPROVE', 'REJECT'));

-- Submit note / reject reason
ALTER TABLE audit_logs ADD COLUMN comment TEXT NULL;

-- Central activity feed: newest first, keyset on (changed_at, id)
CREATE INDEX audit_logs_changed_at_id_idx ON audit_logs (changed_at DESC, id DESC);
