-- ============================================================================
-- Workstream D: spreadsheet import
-- ============================================================================

-- IMPORT joins the audit actions (full list so far)
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE',
                      'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT', 'SUBMIT', 'APPROVE', 'REJECT',
                      'IMPORT'));

-- Every record written by one import shares its batch id
ALTER TABLE audit_logs ADD COLUMN import_batch_id UUID NULL;
CREATE INDEX audit_logs_import_batch_idx ON audit_logs (import_batch_id)
    WHERE import_batch_id IS NOT NULL;
