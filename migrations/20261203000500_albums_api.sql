-- Albums get a public short ID for the API, like photos: 10 random base62
-- characters from a CSPRNG. Internal UUIDs never appear in URLs.
ALTER TABLE albums
    ADD COLUMN short_id text NOT NULL UNIQUE CHECK (short_id ~ '^[0-9A-Za-z]{10}$');

-- Counts, capture date range and cover of every album, from its photos and
-- videos that aren't in the trash. The cover is the chosen one, or the first
-- photo in the album's sort order.
CREATE VIEW album_stats AS
SELECT
    a.id AS album_id,
    count(m.id) FILTER (WHERE m.kind = 'image') AS photo_count,
    count(m.id) FILTER (WHERE m.kind = 'video') AS video_count,
    min(m.captured_at) AS first_capture,
    max(m.captured_at) AS last_capture,
    coalesce(
        (SELECT c.short_id FROM media_items c
         WHERE c.id = a.cover_item_id AND c.album_id = a.id AND c.trashed_at IS NULL),
        (SELECT f.short_id FROM media_items f
         WHERE f.album_id = a.id AND f.trashed_at IS NULL
         ORDER BY
             CASE WHEN a.sort_order = 'manual' THEN f.manual_sort_key END ASC NULLS LAST,
             CASE WHEN a.sort_order = 'capture_desc' THEN f.captured_at END DESC NULLS LAST,
             f.captured_at ASC NULLS LAST, f.created_at, f.id
         LIMIT 1)
    ) AS cover_short_id
FROM albums a
LEFT JOIN media_items m ON m.album_id = a.id AND m.trashed_at IS NULL
GROUP BY a.id;
