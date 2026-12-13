-- ============================================================================
-- Commentary blocks on dashboards: `note` items in dashboard_charts, and every
-- saved version of each so people can see how the story changed.
-- ============================================================================

CREATE TABLE dashboard_note_versions (
    id UUID PRIMARY KEY,
    chart_id UUID NOT NULL REFERENCES dashboard_charts(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    config JSONB NOT NULL,
    saved_by TEXT NOT NULL,
    saved_by_id UUID NULL REFERENCES users(id),
    saved_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX dashboard_note_versions_chart_idx ON dashboard_note_versions (chart_id, saved_at DESC);

ALTER TABLE dashboard_charts DROP CONSTRAINT dashboard_charts_kind_check;
ALTER TABLE dashboard_charts ADD CONSTRAINT dashboard_charts_kind_check
    CHECK (kind IN ('bar', 'pie', 'line', 'table', 'trend', 'scatter', 'kpi', 'history', 'note'));
