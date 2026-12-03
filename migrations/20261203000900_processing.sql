-- [metadata] Fields normalized from the raw metadata (camera, lens, times,
-- GPS, serial numbers, ...). Like the raw JSON, read only through
-- crates/server/src/db/metadata.rs.
ALTER TABLE media_metadata ADD COLUMN normalized jsonb NOT NULL DEFAULT '{}';

-- When the worker finished processing the item; null until then.
ALTER TABLE media_items ADD COLUMN processed_at timestamptz;
