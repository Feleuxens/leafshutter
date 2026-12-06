-- Which metadata visitors see, per album (#88). A list of field names
-- (["camera", "lens", ...]); NULL: the album shows what its parent shows,
-- and at the top, what the site's default shows. Field names are defined
-- in crates/core (MetadataField); unknown names show nothing.
ALTER TABLE albums ADD COLUMN metadata_shown jsonb
    CHECK (jsonb_typeof(metadata_shown) = 'array');

-- The nearest list set on the album or an ancestor, stored like the other
-- effective settings (albums::refresh_effective) so lists of albums need no
-- walk up the tree. NULL: none is set on the path, so the site's default
-- applies; that way a change of the default takes effect at once.
ALTER TABLE albums ADD COLUMN effective_metadata_shown jsonb
    CHECK (jsonb_typeof(effective_metadata_shown) = 'array');
