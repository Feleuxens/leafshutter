-- How an image stores its HDR data, found on upload: Apple's gain map, an
-- Ultra HDR / ISO 21496-1 gain map, or a PQ or HLG transfer. NULL for SDR.
-- Its HDR derivatives are files with media_files.is_hdr.
ALTER TABLE media_items ADD COLUMN hdr_format text
    CHECK (hdr_format IN ('apple', 'gain_map', 'pq', 'hlg'));
