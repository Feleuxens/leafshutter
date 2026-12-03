-- A tiny ThumbHash of the photo (about 25 bytes), shown blurred while the
-- real image loads.
ALTER TABLE media_items ADD COLUMN placeholder bytea CHECK (length(placeholder) <= 64);
