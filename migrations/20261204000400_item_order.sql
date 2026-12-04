-- The order of an album's photos and videos, in one place: the grid, the
-- photo view's neighbours, reordering and the album's default cover follow
-- it. Filter on album_id, so Postgres orders one album only.
-- Bursts share a capture second; the file name keeps their order.
CREATE VIEW media_item_order AS
SELECT
    m.id AS item_id,
    m.album_id,
    row_number() OVER (
        PARTITION BY m.album_id
        ORDER BY
            CASE WHEN a.sort_order = 'manual' THEN m.manual_sort_key END ASC NULLS LAST,
            CASE WHEN a.sort_order = 'capture_desc' THEN m.captured_at END DESC NULLS LAST,
            CASE WHEN a.sort_order = 'capture_desc' THEN m.original_filename END DESC,
            m.captured_at ASC NULLS LAST, m.original_filename, m.created_at, m.id
    ) AS position
FROM media_items m
JOIN albums a ON a.id = m.album_id
WHERE m.trashed_at IS NULL;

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
        (SELECT f.short_id FROM media_item_order o JOIN media_items f ON f.id = o.item_id
         WHERE o.album_id = a.id
         ORDER BY o.position
         LIMIT 1)
    ) AS cover_short_id
FROM albums a
LEFT JOIN media_items m ON m.album_id = a.id AND m.trashed_at IS NULL
GROUP BY a.id;
