-- Microsoft Entra ID sign-in (AUTH_MODE=entra). A person who signs in is matched
-- to a users row by their Entra object id (the token's `oid` claim, stable for
-- the life of the account) and created on first sign-in. Demo users have no oid.
ALTER TABLE users ADD COLUMN entra_oid TEXT NULL UNIQUE;
ALTER TABLE users ADD COLUMN email TEXT NULL;
ALTER TABLE users ADD COLUMN last_sign_in_at TIMESTAMPTZ NULL;
