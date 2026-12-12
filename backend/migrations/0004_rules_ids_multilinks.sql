-- ============================================================================
-- Workstream B: team's own IDs, one-to-many links
-- Column rules (unique, min/max, pattern, allow_multiple) live in
-- field_definitions.config and need no schema change.
-- ============================================================================

-- Each table either generates codes (PRT-001) or uses the team's own numbers
ALTER TABLE item_types
    ADD COLUMN id_mode TEXT NOT NULL DEFAULT 'auto'
        CHECK (id_mode IN ('auto', 'user'));

-- A link field may hold several targets: one row per target, kept in order
ALTER TABLE item_links DROP CONSTRAINT item_links_source_item_id_source_field_key_key;
ALTER TABLE item_links
    ADD CONSTRAINT item_links_source_field_target_key
        UNIQUE (source_item_id, source_field_key, target_item_id);
ALTER TABLE item_links ADD COLUMN position INT NOT NULL DEFAULT 0;
