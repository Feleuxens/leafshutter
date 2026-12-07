-- The check for new releases (#105): what GitHub listed at the last
-- successful check, and when the worker last tried. One row at most.
CREATE TABLE update_check (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- Stable releases: [{"version": "v1.2.3", "url": "…", "security": false}]
    releases jsonb NOT NULL DEFAULT '[]',
    -- The last successful check; NULL before the first.
    checked_at timestamptz,
    -- The last try, successful or not.
    attempted_at timestamptz NOT NULL,
    -- Why the last try failed; NULL when it worked.
    error text
);

-- "Test encoder" in Settings → Server (#50): a short generated clip through
-- the chosen video encoder, run by a worker, and what came of it.
CREATE TABLE encoder_tests (
    id          uuid PRIMARY KEY,
    -- software, vaapi, qsv or nvenc
    encoder     text NOT NULL,
    status      text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'passed', 'failed')),
    -- What worked, or the error.
    message     text,
    created_at  timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
