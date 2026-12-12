-- ============================================================================
-- File attachments on records (test reports, supplier certificates, drawings)
-- ============================================================================
-- The bytes live in the database, so every backup (pg_dump) and restore
-- (scripts/restore.sh) carries them with the records they belong to, and an
-- upload commits or rolls back with its audit row (invariant 3).
--
-- Identical files are stored once (by SHA-256): a new revision copies its
-- attachment rows, and the same certificate on several suppliers shares one blob.

CREATE TABLE attachment_blobs (
    id UUID PRIMARY KEY,
    sha256 TEXT NOT NULL UNIQUE CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    size_bytes BIGINT NOT NULL CHECK (size_bytes > 0),
    content BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (octet_length(content) = size_bytes)
);

-- Already-compressed files (PDF, images, Office) gain nothing from TOAST compression
ALTER TABLE attachment_blobs ALTER COLUMN content SET STORAGE EXTERNAL;

-- One file on one revision of a record. Revisions own their attachments, so a
-- Released revision's files are as fixed as its values (invariant 4).
CREATE TABLE attachments (
    id UUID PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    blob_id UUID NOT NULL REFERENCES attachment_blobs(id) ON DELETE RESTRICT,
    filename TEXT NOT NULL CHECK (length(filename) BETWEEN 1 AND 200),
    content_type TEXT NOT NULL,
    -- How the browser can show it: image, pdf, text, or none (download only)
    preview TEXT NOT NULL CHECK (preview IN ('image', 'pdf', 'text', 'none')),
    size_bytes BIGINT NOT NULL CHECK (size_bytes > 0),
    sha256 TEXT NOT NULL,
    uploaded_by TEXT NOT NULL,
    uploaded_by_id UUID NULL REFERENCES users(id),
    uploaded_at TIMESTAMPTZ NOT NULL,
    position INT NOT NULL DEFAULT 0
);

CREATE INDEX attachments_item_idx ON attachments (item_id, position, uploaded_at);
CREATE INDEX attachments_blob_idx ON attachments (blob_id);

-- ATTACH / DETACH join the audit actions (full list so far)
ALTER TABLE audit_logs DROP CONSTRAINT audit_logs_action_check;
ALTER TABLE audit_logs ADD CONSTRAINT audit_logs_action_check
    CHECK (action IN ('CREATE', 'UPDATE_FIELD', 'ADD_LINK', 'REMOVE_LINK', 'REVISE', 'RELEASE',
                      'OBSOLETE', 'CLEAR_SUSPECT', 'MARK_SUSPECT', 'SUBMIT', 'APPROVE', 'REJECT',
                      'IMPORT', 'BASELINE', 'APPROVE_STEP', 'ATTACH', 'DETACH'));
