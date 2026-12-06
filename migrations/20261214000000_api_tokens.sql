-- API tokens for integrations (#20).

-- A token acts for its user, with the user's current role, limited to its
-- scopes. The token is shown once when it is made; only its SHA-256 hash is
-- stored, so a database dump can't be used to call the API. `hint` is the
-- start of the token (`lsh_` and four characters), so the user can tell
-- tokens apart.
CREATE TABLE api_tokens (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name          text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    token_hash    bytea NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    hint          text NOT NULL CHECK (hint ~ '^lsh_[0-9A-Za-z]{4}$'),
    scopes        text[] NOT NULL
                  CHECK (cardinality(scopes) >= 1
                         AND scopes <@ ARRAY['albums:read', 'albums:write', 'media:upload']),
    created_at    timestamptz NOT NULL DEFAULT now(),
    -- Null: the token doesn't expire.
    expires_at    timestamptz,
    -- Updated at most once a minute.
    last_used_at  timestamptz
);

CREATE INDEX api_tokens_user_idx ON api_tokens (user_id);
