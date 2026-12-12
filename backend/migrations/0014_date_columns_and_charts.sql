-- Date columns: values are stored in items.properties as "YYYY-MM-DD" text.
ALTER TABLE field_definitions DROP CONSTRAINT field_definitions_data_type_check;
ALTER TABLE field_definitions ADD CONSTRAINT field_definitions_data_type_check
    CHECK (data_type IN ('text', 'number', 'boolean', 'enum', 'unit_number', 'record_link', 'lookup', 'date'));

-- More chart kinds: pivot table, trend over a date column, scatter, single number
ALTER TABLE dashboard_charts DROP CONSTRAINT dashboard_charts_kind_check;
ALTER TABLE dashboard_charts ADD CONSTRAINT dashboard_charts_kind_check
    CHECK (kind IN ('bar', 'pie', 'line', 'table', 'trend', 'scatter', 'kpi'));
