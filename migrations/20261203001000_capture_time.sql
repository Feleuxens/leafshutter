-- Capture times: where the time came from, and where its time zone came from.
ALTER TABLE media_items DROP CONSTRAINT media_items_capture_time_source_check;
ALTER TABLE media_items ADD CONSTRAINT media_items_capture_time_source_check
    CHECK (capture_time_source IN ('exif', 'xmp', 'video', 'file_modified', 'manual'));

ALTER TABLE media_items ADD COLUMN capture_zone_source text
    CHECK (capture_zone_source IN ('file', 'upload', 'album', 'instance'));

-- Bursts share a capture second; the file name keeps their order.
CREATE OR REPLACE VIEW album_stats AS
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
             CASE WHEN a.sort_order = 'capture_desc' THEN f.original_filename END DESC,
             f.captured_at ASC NULLS LAST, f.original_filename, f.created_at, f.id
         LIMIT 1)
    ) AS cover_short_id
FROM albums a
LEFT JOIN media_items m ON m.album_id = a.id AND m.trashed_at IS NULL
GROUP BY a.id;
