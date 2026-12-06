-- Site-wide defaults for album settings. An album stores its own choice, or
-- NULL to follow the site's default (a setting an admin edits), as it
-- already does for search engines, metadata and time zone. The functions
-- below give the value that applies; their fallbacks are the defaults in
-- crates/server/src/settings (a test keeps them in step).
--
-- Values equal to the old column defaults become NULL: they were never
-- chosen, and the site defaults start out the same, so nothing changes
-- until an admin changes a default.

ALTER TABLE albums ALTER COLUMN downloads DROP NOT NULL, ALTER COLUMN downloads DROP DEFAULT;
UPDATE albums SET downloads = NULL WHERE downloads = 'off';

ALTER TABLE albums ALTER COLUMN archive_videos DROP NOT NULL,
                   ALTER COLUMN archive_videos DROP DEFAULT;
UPDATE albums SET archive_videos = NULL WHERE archive_videos;

ALTER TABLE albums ALTER COLUMN sort_order DROP NOT NULL, ALTER COLUMN sort_order DROP DEFAULT;
UPDATE albums SET sort_order = NULL WHERE sort_order = 'capture_asc';

-- What visitors may download from an album: its own choice, else the
-- site's (`downloads.default`).
CREATE FUNCTION album_downloads(own text) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT coalesce(own,
                    (SELECT s.value #>> '{}' FROM settings s WHERE s.key = 'downloads.default'),
                    'off')
$$;

-- Whether an album's archive includes its videos (`downloads.archive_videos`).
CREATE FUNCTION album_archive_videos(own boolean) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT coalesce(own,
                    (SELECT (s.value #>> '{}')::boolean FROM settings s
                     WHERE s.key = 'downloads.archive_videos'),
                    true)
$$;

-- How an album sorts its photos and videos (`albums.sort_order`).
CREATE FUNCTION album_sort_order(own text) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT coalesce(own,
                    (SELECT s.value #>> '{}' FROM settings s WHERE s.key = 'albums.sort_order'),
                    'capture_asc')
$$;

CREATE OR REPLACE VIEW media_item_order AS
SELECT
    m.id AS item_id,
    m.album_id,
    row_number() OVER (
        PARTITION BY m.album_id
        ORDER BY
            CASE WHEN album_sort_order(a.sort_order) = 'manual' THEN m.manual_sort_key END ASC NULLS LAST,
            CASE WHEN album_sort_order(a.sort_order) = 'capture_desc' THEN m.captured_at END DESC NULLS LAST,
            CASE WHEN album_sort_order(a.sort_order) = 'capture_desc' THEN m.original_filename END DESC,
            m.captured_at ASC NULLS LAST, m.original_filename, m.created_at, m.id
    ) AS position
FROM media_items m
JOIN albums a ON a.id = m.album_id
WHERE m.trashed_at IS NULL;
