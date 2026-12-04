-- The site's logo and favicon, uploaded by admins. Each upload is processed
-- by the worker (re-encoded through vips, SVG logos cleaned) before it is
-- served. `files` maps public names (which include the version, so they can
-- be cached for good) to storage paths.
CREATE TABLE site_assets (
    kind        text PRIMARY KEY CHECK (kind IN ('logo', 'favicon')),
    status      text NOT NULL CHECK (status IN ('processing', 'ready', 'failed')),
    -- The uploaded file, until the worker has processed it.
    upload_path text,
    files       jsonb NOT NULL DEFAULT '{}',
    width       integer CHECK (width > 0),
    height      integer CHECK (height > 0),
    version     integer NOT NULL DEFAULT 0,
    error       text,
    updated_at  timestamptz NOT NULL DEFAULT now()
);
