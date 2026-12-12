-- ============================================================================
-- Conditional formatting: each table's ordered list of colour rules, shared by
-- everyone who opens the table ("red when stock is below minimum").
-- ============================================================================

CREATE TABLE format_rules (
    item_type_id UUID PRIMARY KEY REFERENCES item_types(id) ON DELETE CASCADE,
    -- [{ field_key, operator, value?, compare_to?, color, apply_to }]
    rules JSONB NOT NULL DEFAULT '[]',
    updated_by_id UUID NULL REFERENCES users(id),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
