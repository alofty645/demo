-- Demo identities for the "acting as" picker (no sign-in in the POC).
CREATE TABLE users (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    title TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('Engineer', 'Approver'))
);

INSERT INTO users (id, name, title, role) VALUES
    ('00000000-0000-7000-8000-000000000001', 'Sam Lee', 'Design Engineer', 'Engineer'),
    ('00000000-0000-7000-8000-000000000002', 'Priya Shah', 'Engineering Manager', 'Approver'),
    ('00000000-0000-7000-8000-000000000003', 'Alex Chen', 'Quality Lead', 'Approver'),
    ('00000000-0000-7000-8000-000000000004', 'Jordan Taylor', 'Manufacturing Engineer', 'Engineer');

-- Name columns stay as the readable record; the id columns link to the user.
ALTER TABLE audit_logs ADD COLUMN changed_by_id UUID NULL REFERENCES users(id);
ALTER TABLE items ADD COLUMN created_by_id UUID NULL REFERENCES users(id);
