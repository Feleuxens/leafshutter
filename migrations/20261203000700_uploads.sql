-- Uploads in progress through tusd. The upload ID is chosen by the server in
-- the pre-create hook (22 random base62 characters) and is the secret in the
-- upload URL. Rows are deleted when the upload is handled, cancelled, or
-- older than 24 hours.

CREATE TABLE uploads (
    id                uuid PRIMARY KEY,
    tus_id            text NOT NULL UNIQUE CHECK (tus_id ~ '^[0-9A-Za-z]{22}$'),
    user_id           uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    album_id          uuid NOT NULL REFERENCES albums (id) ON DELETE CASCADE,
    -- [personal] As sent by the uploader.
    filename          text NOT NULL,
    declared_size     bigint NOT NULL CHECK (declared_size >= 0),
    -- Options sent with the upload: time zone, file time, duplicates, external ID.
    options           jsonb NOT NULL DEFAULT '{}',
    created_at        timestamptz NOT NULL DEFAULT now(),
    -- Set once the server has handled the finished file.
    finished_at       timestamptz,
    -- What happened to the file, for clients that missed the final response.
    result            jsonb
);

CREATE INDEX uploads_created_idx ON uploads (created_at);
