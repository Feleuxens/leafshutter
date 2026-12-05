-- HLS renditions of videos: each playlist and segment is a media_files row,
-- named by its path relative to the master playlist ('master.m3u8',
-- '720/index.m3u8', '720/init.mp4', '720/seg-00000.m4s'), so the playlists'
-- relative references resolve. Storage paths stay random. A rendition set
-- uses its own generation numbers, independent of the poster's: a new poster
-- doesn't need a new encode.
ALTER TABLE media_files
    ADD COLUMN name text CHECK (name ~ '^[A-Za-z0-9_-]+(/[A-Za-z0-9_.-]+)*\.[a-z0-9]+$'
                                AND name !~ '(^|/)\.\.?(/|$)');

ALTER TABLE media_files
    ADD CONSTRAINT media_files_rendition_named
    CHECK ((role IN ('playlist', 'segment')) = (name IS NOT NULL));

CREATE UNIQUE INDEX media_files_rendition_name ON media_files (item_id, item_version, generation, name)
    WHERE name IS NOT NULL;
