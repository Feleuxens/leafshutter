-- Removal requests (#90): visitors ask from a photo's page for the photo to
-- be taken down; owners and admins (and, when the setting allows, the
-- album's owner) delete it for good, hide it, or dismiss the request.

-- A hidden photo or video is seen only by its album's owner and admins:
-- it leaves every page, list, search, feed and archive, and its media key
-- is renewed. NULL: not hidden.
ALTER TABLE media_items ADD COLUMN hidden_at timestamptz;

-- Counts, dates and the cover as visitors see them: without hidden items.
CREATE OR REPLACE VIEW album_stats AS
SELECT
    a.id AS album_id,
    count(m.id) FILTER (WHERE m.kind = 'image') AS photo_count,
    count(m.id) FILTER (WHERE m.kind = 'video') AS video_count,
    min(m.captured_at) AS first_capture,
    max(m.captured_at) AS last_capture,
    coalesce(
        (SELECT c.short_id FROM media_items c
         WHERE c.id = a.cover_item_id AND c.album_id = a.id AND c.trashed_at IS NULL
           AND c.hidden_at IS NULL),
        (SELECT f.short_id FROM media_item_order o JOIN media_items f ON f.id = o.item_id
         WHERE o.album_id = a.id AND f.hidden_at IS NULL
         ORDER BY o.position
         LIMIT 1)
    ) AS cover_short_id
FROM albums a
LEFT JOIN media_items m ON m.album_id = a.id AND m.trashed_at IS NULL AND m.hidden_at IS NULL
GROUP BY a.id;

CREATE TABLE removal_requests (
    id          uuid PRIMARY KEY,
    -- The photo asked about. NULL once it was deleted: the request keeps
    -- only the note that it was (status 'deleted').
    item_id     uuid REFERENCES media_items (id) ON DELETE SET NULL,
    album_id    uuid REFERENCES albums (id) ON DELETE SET NULL,
    -- [personal] As the visitor typed them, for the reply.
    name        text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    contact     text NOT NULL CHECK (length(contact) BETWEEN 1 AND 300),
    reason      text NOT NULL CHECK (length(reason) BETWEEN 1 AND 2000),
    status      text NOT NULL DEFAULT 'open'
                CHECK (status IN ('open', 'deleted', 'hidden', 'dismissed')),
    created_at  timestamptz NOT NULL DEFAULT now(),
    -- When and by whom it was closed. Closed requests are deleted after
    -- the retention period (`removal_requests.retention_days`).
    closed_at   timestamptz,
    closed_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    CHECK ((status = 'open') = (closed_at IS NULL))
);
CREATE INDEX removal_requests_open_idx ON removal_requests (created_at) WHERE status = 'open';
CREATE INDEX removal_requests_closed_idx ON removal_requests (closed_at) WHERE status <> 'open';
CREATE INDEX removal_requests_item_idx ON removal_requests (item_id);
