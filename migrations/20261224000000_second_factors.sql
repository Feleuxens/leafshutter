-- Second factors (#19): passkeys (WebAuthn), an authenticator app (TOTP)
-- and one-time recovery codes. Admins can require a second factor for admin
-- and owner accounts (`auth.require_second_factor`).

-- An authenticator app. The secret is encrypted with the key from the
-- environment, like secret settings; `confirmed_at` is set once the user
-- typed a first code, and only confirmed apps count.
CREATE TABLE user_totp (
    user_id          uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    secret_nonce     bytea NOT NULL,
    secret_cipher    bytea NOT NULL,
    secret_key_id    text NOT NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    confirmed_at     timestamptz,
    -- The last time step whose code was used, so each code works once.
    last_used_step   bigint
);

-- Passkeys: the credential as webauthn-rs keeps it (public key, counter,
-- flags; no secret), and a name the user chose.
CREATE TABLE user_passkeys (
    id             uuid PRIMARY KEY,
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name           text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    credential_id  bytea NOT NULL UNIQUE,
    credential     jsonb NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    last_used_at   timestamptz
);
CREATE INDEX user_passkeys_user_idx ON user_passkeys (user_id);

-- Recovery codes, as SHA-256 of the normalized code (80 random bits each).
-- A used code is deleted.
CREATE TABLE recovery_codes (
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash  bytea NOT NULL CHECK (length(code_hash) = 32),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, code_hash)
);

-- A sign-in between the password and the second factor, or before a
-- required second factor is added. The browser holds a random token in the
-- cookie __Host-ls_pending; only its SHA-256 is stored. Five minutes, five
-- wrong codes.
CREATE TABLE pending_sign_ins (
    token_hash     bytea PRIMARY KEY CHECK (length(token_hash) = 32),
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- 'verify': the account has a second factor to use. 'enroll': it must
    -- add one first.
    purpose        text NOT NULL CHECK (purpose IN ('verify', 'enroll')),
    user_agent     text,
    failures       integer NOT NULL DEFAULT 0,
    created_at     timestamptz NOT NULL DEFAULT now(),
    expires_at     timestamptz NOT NULL
);
CREATE INDEX pending_sign_ins_expires_idx ON pending_sign_ins (expires_at);

-- WebAuthn ceremonies in progress (registering a passkey, signing in or
-- confirming with one), by session or pending sign-in. Two minutes.
CREATE TABLE passkey_challenges (
    id           uuid PRIMARY KEY,
    -- One of these is set.
    session_id   uuid REFERENCES sessions (id) ON DELETE CASCADE,
    pending_hash bytea REFERENCES pending_sign_ins (token_hash) ON DELETE CASCADE,
    purpose      text NOT NULL CHECK (purpose IN ('register', 'authenticate', 'reauthenticate')),
    -- The passkey's name, when registering.
    name         text,
    state        jsonb NOT NULL,
    expires_at   timestamptz NOT NULL,
    CHECK ((session_id IS NULL) <> (pending_hash IS NULL))
);
CREATE INDEX passkey_challenges_session_idx ON passkey_challenges (session_id);
CREATE INDEX passkey_challenges_pending_idx ON passkey_challenges (pending_hash);

-- When the session last confirmed the password or a passkey, for removing
-- a second factor or making new recovery codes.
ALTER TABLE sessions ADD COLUMN reauthenticated_at timestamptz;
