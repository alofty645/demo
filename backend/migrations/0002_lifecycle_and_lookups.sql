-- ============================================================================
-- Lifecycle state, classification, lookup fields, RELEASE audit action
-- ============================================================================

-- Items: lifecycle state (Draft -> Released -> Obsolete) and classification hook
ALTER TABLE items
    ADD COLUMN lifecycle_state TEXT NOT NULL DEFAULT 'Draft'
        CHECK (lifecycle_state IN ('Draft', 'Released', 'Obsolete')),
    ADD COLUMN classification TEXT NULL;

-- Revisions are plain letters: A, B, ..., Z, AA, ...
ALTER TABLE items ALTER COLUMN revision SET DEFAULT 'A';
UPDATE items SET revision = split_part(revision, '.', 2) WHERE revision LIKE '%.%';

-- Allow computed lookup fields
ALTER TABLE field_definitions DROP CONSTRAINT field_definitions_data_type_check;
ALTER TABLE field_definitions ADD CONSTRAINT field_definitions_data_type_check
    CHECK (data_type IN ('text', 'number', 'boolean', 'enum', 'unit_number', 'record_link', 'lookup'));

-- Reserve lifecycle_state and classification as field keys
ALTER TABLE field_definitions DROP CONSTRAINT field_key_not_reserved;
ALTER TABLE field_definitions ADD CONSTRAINT field_key_not_reserved
    CHECK (key NOT IN ('id', 'item_code', 'revision', 'lifecycle_state', 'classification', 'links', 'lookups', 'created_at', 'updated_at'));

-- Audit actions for lifecycle transitions
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE', 'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT'));
