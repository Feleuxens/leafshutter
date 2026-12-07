-- Album pages, replacements, album passwords, removal requests, second
-- factors and job notifications. One migration for all changes made since
-- the last pushed one; the sections below were separate migrations before.

-- --- Album button and SEO texts -------------------------------------------

-- An album's call-to-action button and its texts for search results and
-- link previews (#29). Empty means not set: the button shows only when both
-- its label and its address are set, and the SEO texts fall back to the
-- album's title and description.

ALTER TABLE albums
    ADD COLUMN button_label    text NOT NULL DEFAULT '' CHECK (length(button_label) <= 60),
    -- An http:// or https:// address, checked by the server
    -- (leafshutter_core::links::web_address).
    ADD COLUMN button_url      text NOT NULL DEFAULT ''
                               CHECK (button_url = '' OR button_url ~ '^https?://'),
    ADD COLUMN seo_title       text NOT NULL DEFAULT '' CHECK (length(seo_title) <= 200),
    ADD COLUMN seo_description text NOT NULL DEFAULT '' CHECK (length(seo_description) <= 500);

-- --- Replacements ---------------------------------------------------------

-- Replacing a photo or video (#35). The uploaded file waits as a
-- 'replacement' while the worker checks it and makes its derivatives; the
-- item keeps showing its current version meanwhile. Once everything is
-- made, the replacement becomes the original of the next version in one
-- transaction, and the previous original and its derivatives are deleted.
-- An item has at most one replacement: a newer upload supersedes it.

ALTER TABLE media_files DROP CONSTRAINT media_files_role_check;
ALTER TABLE media_files ADD CONSTRAINT media_files_role_check CHECK (role IN
    ('original', 'derivative', 'poster', 'playlist', 'segment', 'download', 'replacement'));
CREATE UNIQUE INDEX media_files_single_replacement ON media_files (item_id)
    WHERE role = 'replacement';

-- --- Album unlocks --------------------------------------------------------

-- Albums a visitor unlocked with their password (#27). The visitor's browser
-- holds a random token in the cookie __Host-ls_visit, which lasts until the
-- browser is closed; only its SHA-256 is stored here. Each unlock also ends
-- 24 hours after it was granted, and changing or removing an album's
-- password deletes its rows, so access ends at once. The worker deletes
-- expired rows. The token is set only when someone types a correct album
-- password; it identifies nothing else and is never counted.

CREATE TABLE album_unlocks (
    visit_hash  bytea NOT NULL CHECK (length(visit_hash) = 32),
    -- The album whose password was typed. Its child albums and their photos
    -- are covered too, unless they have a password of their own.
    album_id    uuid NOT NULL REFERENCES albums (id) ON DELETE CASCADE,
    unlocked_at timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (visit_hash, album_id)
);
CREATE INDEX album_unlocks_album_idx ON album_unlocks (album_id);
CREATE INDEX album_unlocks_expires_idx ON album_unlocks (expires_at);

-- --- Removal requests -----------------------------------------------------

-- Removal requests (#90): visitors ask from a photo's page for the photo to
-- be taken down; owners and admins (and, when the setting allows, the
-- album's owner) delete it for good, hide it, or dismiss the request.

-- A hidden photo or video is seen only by its album's owner and admins:
-- it leaves every page, list, search, feed and archive, and its media key
-- is renewed. NULL: not hidden.
ALTER TABLE media_items ADD COLUMN hidden_at timestamptz;

-- Counts, dates and the cover as visitors see them: without hidden items.
CREATE OR REPLACE VIEW album_stats AS
SELECT
    a.id AS album_id,
    count(m.id) FILTER (WHERE m.kind = 'image') AS photo_count,
    count(m.id) FILTER (WHERE m.kind = 'video') AS video_count,
    min(m.captured_at) AS first_capture,
    max(m.captured_at) AS last_capture,
    coalesce(
        (SELECT c.short_id FROM media_items c
         WHERE c.id = a.cover_item_id AND c.album_id = a.id AND c.trashed_at IS NULL
           AND c.hidden_at IS NULL),
        (SELECT f.short_id FROM media_item_order o JOIN media_items f ON f.id = o.item_id
         WHERE o.album_id = a.id AND f.hidden_at IS NULL
         ORDER BY o.position
         LIMIT 1)
    ) AS cover_short_id
FROM albums a
LEFT JOIN media_items m ON m.album_id = a.id AND m.trashed_at IS NULL AND m.hidden_at IS NULL
GROUP BY a.id;

CREATE TABLE removal_requests (
    id          uuid PRIMARY KEY,
    -- The photo asked about. NULL once it was deleted: the request keeps
    -- only the note that it was (status 'deleted').
    item_id     uuid REFERENCES media_items (id) ON DELETE SET NULL,
    album_id    uuid REFERENCES albums (id) ON DELETE SET NULL,
    -- [personal] As the visitor typed them, for the reply.
    name        text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    contact     text NOT NULL CHECK (length(contact) BETWEEN 1 AND 300),
    reason      text NOT NULL CHECK (length(reason) BETWEEN 1 AND 2000),
    status      text NOT NULL DEFAULT 'open'
                CHECK (status IN ('open', 'deleted', 'hidden', 'dismissed')),
    created_at  timestamptz NOT NULL DEFAULT now(),
    -- When and by whom it was closed. Closed requests are deleted after
    -- the retention period (`removal_requests.retention_days`).
    closed_at   timestamptz,
    closed_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    CHECK ((status = 'open') = (closed_at IS NULL))
);
CREATE INDEX removal_requests_open_idx ON removal_requests (created_at) WHERE status = 'open';
CREATE INDEX removal_requests_closed_idx ON removal_requests (closed_at) WHERE status <> 'open';
CREATE INDEX removal_requests_item_idx ON removal_requests (item_id);

-- --- Second factors -------------------------------------------------------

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

-- --- Job notifications ----------------------------------------------------

-- Workers wake up as soon as a job is due, instead of on their next poll:
-- every job that becomes queued and due sends a notification on the channel
-- `leafshutter_jobs`, whichever code queued it. Workers still poll, for jobs
-- that become due later (`run_after`) and expired leases.
CREATE FUNCTION jobs_notify() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status = 'queued' AND NEW.run_after <= now() THEN
        -- Postgres sends identical notifications of one transaction once.
        PERFORM pg_notify('leafshutter_jobs', NEW.kind);
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER jobs_notify
    AFTER INSERT OR UPDATE OF status, run_after ON jobs
    FOR EACH ROW EXECUTE FUNCTION jobs_notify();
