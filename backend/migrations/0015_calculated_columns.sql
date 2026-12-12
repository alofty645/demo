-- Calculated columns: `formula` fields hold an expression over the record's
-- number and date columns, worked out on read (nothing in items.properties).
ALTER TABLE field_definitions DROP CONSTRAINT field_definitions_data_type_check;
ALTER TABLE field_definitions ADD CONSTRAINT field_definitions_data_type_check
    CHECK (data_type IN ('text', 'number', 'boolean', 'enum', 'unit_number', 'record_link', 'lookup', 'date', 'formula'));
