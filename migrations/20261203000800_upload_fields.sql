-- What an upload brings besides the file.
ALTER TABLE media_items
    -- [personal] The file name as uploaded; used to keep bursts in order and
    -- for download names. Never shown to visitors by default.
    ADD COLUMN original_filename text NOT NULL DEFAULT '',
    -- The file's modification time, sent by the uploader because tus doesn't
    -- keep it. The capture time falls back to it.
    ADD COLUMN file_modified_at timestamptz,
    -- The time zone chosen for the upload, for capture times without offset.
    ADD COLUMN upload_time_zone text;
