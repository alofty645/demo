-- ============================================================================
-- Windchill references (read-only). Windchill stays the master for parts,
-- documents and change notices. Each Windchill object a record refers to is
-- mirrored as a read-only record in a Windchill table (item_types.is_external,
-- external_source 'windchill:<kind>'; items.external_id = Windchill's object id,
-- items.external_url = its Windchill page). Records refer to it through an
-- ordinary record_link, so lookups, dashboards, baselines, the relationship
-- map and suspect links all work on Windchill data unchanged.
-- ============================================================================

-- One row per sync run: scheduled or started by someone ("Sync now").
CREATE TABLE windchill_sync_runs (
    id UUID PRIMARY KEY,
    trigger TEXT NOT NULL CHECK (trigger IN ('schedule', 'manual')),
    started_by TEXT NOT NULL,
    started_by_id UUID NULL REFERENCES users(id),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ NULL,
    status TEXT NOT NULL DEFAULT 'running'
        CHECK (status IN ('running', 'ok', 'partial', 'failed')),
    -- Objects compared, objects whose values changed, links flagged suspect,
    -- objects Windchill no longer returns, objects that could not be read
    checked INT NOT NULL DEFAULT 0,
    changed INT NOT NULL DEFAULT 0,
    flagged_links INT NOT NULL DEFAULT 0,
    missing INT NOT NULL DEFAULT 0,
    errors INT NOT NULL DEFAULT 0,
    message TEXT NULL,
    -- { changed: [{ number, kind, fields }], missing: [number] } (capped)
    details JSONB NOT NULL DEFAULT '{}'
);

CREATE INDEX windchill_sync_runs_started_idx ON windchill_sync_runs (started_at DESC);

-- A lease so only one sync runs at a time across API processes. A crashed
-- run's lease expires instead of blocking syncs forever.
CREATE TABLE windchill_sync_lease (
    id INT PRIMARY KEY CHECK (id = 1),
    run_id UUID NULL,
    held_until TIMESTAMPTZ NULL
);
INSERT INTO windchill_sync_lease (id) VALUES (1);

-- A Windchill object is mirrored once per table
CREATE UNIQUE INDEX items_external_id_idx ON items (item_type_id, external_id)
    WHERE external_id IS NOT NULL AND is_latest = TRUE;
