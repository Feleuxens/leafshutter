-- Signed-in sessions. The cookie holds a random token; only its SHA-256 hash
-- is stored, so a database dump can't be used to take over a session.

CREATE TABLE sessions (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token_hash    bytea NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    -- Sent back in the X-CSRF-Token header with every state-changing request.
    csrf_token    text NOT NULL,
    -- [personal] Browser and system, shown in the user's list of sessions.
    user_agent    text,
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_used_at  timestamptz NOT NULL DEFAULT now(),
    -- Absolute end, set at sign-in from the session lifetime setting.
    expires_at    timestamptz NOT NULL
);

CREATE INDEX sessions_user_idx ON sessions (user_id);
