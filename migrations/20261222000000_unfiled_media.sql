-- Photos and videos without an album.

-- An item without an album belongs to its owner alone: it is private to the
-- owner and admins, has no public address and is in no list. See
-- docs/privacy-security.md.
ALTER TABLE media_items ALTER COLUMN album_id DROP NOT NULL;
CREATE INDEX media_items_unfiled_idx ON media_items (owner_id, captured_at, id)
    WHERE album_id IS NULL;

-- An upload without an album makes such an item.
ALTER TABLE uploads ALTER COLUMN album_id DROP NOT NULL;
