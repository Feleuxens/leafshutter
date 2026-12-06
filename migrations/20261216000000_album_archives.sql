-- Downloading albums as an archive (#57).

-- Whether an album's archive includes its videos (at the album's download
-- choice). Photos are always included.
ALTER TABLE albums ADD COLUMN archive_videos boolean NOT NULL DEFAULT true;

-- ZIP archives of an album's downloads, built by the `build_archive` job on
-- request and reused until what they contain changes. `content_key` is a
-- hash of everything that decides the archive's content (the album's
-- download setting and metadata policy, its title, and each item's
-- version, generation, kind and title), so a changed album asks for a new
-- archive; the worker deletes archives that are outdated or weren't
-- downloaded for a while. Like media files, the file on disk is deleted
-- before the row.
CREATE TABLE album_archives (
    id                  uuid PRIMARY KEY,
    album_id            uuid NOT NULL REFERENCES albums (id) ON DELETE CASCADE,
    content_key         text NOT NULL CHECK (content_key ~ '^[0-9a-f]{64}$'),
    state               text NOT NULL CHECK (state IN ('building', 'ready', 'failed', 'too_large')),
    -- 0 to 1 while building.
    progress            real NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 1),
    item_count          integer NOT NULL DEFAULT 0 CHECK (item_count >= 0),
    byte_size           bigint CHECK (byte_size >= 0),
    storage_target_id   uuid REFERENCES storage_targets (id),
    storage_path        text UNIQUE
                        CHECK (storage_path ~ '^[A-Za-z0-9_-]+(/[A-Za-z0-9_.-]+)*$'
                               AND storage_path !~ '(^|/)\.\.?(/|$)'),
    error               text,
    created_at          timestamptz NOT NULL DEFAULT now(),
    finished_at         timestamptz,
    -- When a visitor last asked for it; the expiry counts from here.
    last_requested_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (album_id, content_key),
    CHECK ((state = 'ready') = (storage_path IS NOT NULL)),
    CHECK ((storage_path IS NULL) = (storage_target_id IS NULL))
);
