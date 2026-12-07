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
