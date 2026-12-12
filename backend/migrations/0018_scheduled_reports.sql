-- ============================================================================
-- Scheduled reports: a saved schedule on a shared dashboard that keeps a
-- snapshot of the dashboard (every chart's numbers, with the schedule's
-- filters) at a set time. Snapshots are read in the app; email delivery is
-- off until IT provides mail settings (recipients are kept for then).
-- ============================================================================

CREATE TABLE report_schedules (
    id UUID PRIMARY KEY,
    dashboard_id UUID NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    frequency TEXT NOT NULL CHECK (frequency IN ('daily', 'weekdays', 'weekly', 'monthly')),
    time_of_day TEXT NOT NULL CHECK (time_of_day ~ '^([01][0-9]|2[0-3]):[0-5][0-9]$'),
    -- ISO weekday, 1 = Monday (weekly only)
    weekday SMALLINT NULL CHECK (weekday BETWEEN 1 AND 7),
    -- 1..28 so every month has the day (monthly only)
    day_of_month SMALLINT NULL CHECK (day_of_month BETWEEN 1 AND 28),
    timezone TEXT NOT NULL,
    filters JSONB NOT NULL DEFAULT '[]',
    recipients TEXT[] NOT NULL DEFAULT '{}',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    next_run_at TIMESTAMPTZ NULL,
    last_run_at TIMESTAMPTZ NULL,
    last_error TEXT NULL,
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX report_schedules_name_key ON report_schedules (dashboard_id, lower(name));
CREATE INDEX report_schedules_due_idx ON report_schedules (next_run_at) WHERE enabled;

CREATE TABLE report_snapshots (
    id UUID PRIMARY KEY,
    dashboard_id UUID NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    -- NULL for a snapshot someone saved by hand
    schedule_id UUID NULL REFERENCES report_schedules(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    filters JSONB NOT NULL DEFAULT '[]',
    timezone TEXT NOT NULL,
    -- The dashboard as it was: info, filters and every chart with its data
    content JSONB NOT NULL,
    delivery TEXT NOT NULL CHECK (delivery IN ('off', 'sent', 'failed')),
    delivery_note TEXT NULL,
    -- NULL when the scheduler took it
    created_by_id UUID NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX report_snapshots_dashboard_idx ON report_snapshots (dashboard_id, created_at DESC);
CREATE INDEX report_snapshots_schedule_idx ON report_snapshots (schedule_id, created_at DESC);

-- "Your report is ready" notifications point at a snapshot
ALTER TABLE notifications ADD COLUMN snapshot_id UUID NULL REFERENCES report_snapshots(id) ON DELETE CASCADE;
ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check;
ALTER TABLE notifications ADD CONSTRAINT notifications_kind_check
    CHECK (kind IN ('approval_waiting', 'approval_progress', 'approved', 'rejected', 'suspect',
                    'report_ready'));
