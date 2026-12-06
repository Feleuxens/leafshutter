-- Regenerating derivatives (#44).

-- One row per regeneration an admin started (in the settings or with
-- `leafshutter regenerate`): what it covers and how many photos and videos
-- it queued. Each item gets a `regenerate_media` job with the run's ID in
-- its payload, so the progress is the share of those jobs that are done.
CREATE TABLE regenerations (
    id          uuid PRIMARY KEY,
    scope       text NOT NULL CHECK (scope IN ('instance', 'album', 'item')),
    -- The album or item it covers; null for the whole instance, or when it
    -- was deleted since.
    album_id    uuid REFERENCES albums (id) ON DELETE SET NULL,
    item_id     uuid REFERENCES media_items (id) ON DELETE SET NULL,
    total       integer NOT NULL DEFAULT 0 CHECK (total >= 0),
    started_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX regenerations_created_idx ON regenerations (created_at DESC);
-- The jobs of one run, for its progress.
CREATE INDEX jobs_run_idx ON jobs ((payload->>'run')) WHERE kind = 'regenerate_media';
