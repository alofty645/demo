-- ============================================================================
-- Baselines that span several tables (a whole product: parts, assemblies, ...)
-- ============================================================================

-- Which tables a baseline covers. A 'table' or 'tables' baseline holds every
-- record of each table listed here, so compare can also report records added
-- since; a 'selection' baseline lists its one table but only the picked records.
CREATE TABLE baseline_tables (
    baseline_id UUID NOT NULL REFERENCES baselines(id) ON DELETE CASCADE,
    item_type_id UUID NOT NULL REFERENCES item_types(id) ON DELETE CASCADE,
    PRIMARY KEY (baseline_id, item_type_id)
);

INSERT INTO baseline_tables (baseline_id, item_type_id)
SELECT id, item_type_id FROM baselines;

-- Each frozen record remembers its table
ALTER TABLE baseline_items ADD COLUMN item_type_id UUID NULL REFERENCES item_types(id) ON DELETE CASCADE;
UPDATE baseline_items bi SET item_type_id = b.item_type_id
FROM baselines b WHERE b.id = bi.baseline_id;
ALTER TABLE baseline_items ALTER COLUMN item_type_id SET NOT NULL;

-- A multi-table baseline belongs to no single table
ALTER TABLE baselines ALTER COLUMN item_type_id DROP NOT NULL;
ALTER TABLE baselines DROP CONSTRAINT baselines_scope_check;
ALTER TABLE baselines ADD CONSTRAINT baselines_scope_check
    CHECK (scope IN ('table', 'selection', 'tables'));
ALTER TABLE baselines ADD CONSTRAINT baselines_scope_table_check
    CHECK ((scope = 'tables') = (item_type_id IS NULL));

-- Multi-table baseline names are unique among themselves
CREATE UNIQUE INDEX baselines_multi_name_unique ON baselines (lower(btrim(name)))
    WHERE item_type_id IS NULL;
