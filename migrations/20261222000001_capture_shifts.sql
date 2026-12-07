-- Corrected capture times (#34).

-- Seconds added to the capture time by hand, so the time read from the file
-- is captured_at minus this. Undoing the shift subtracts it again. The
-- original file is never changed, and a replacement keeps the shifted time.
ALTER TABLE media_items
    ADD COLUMN capture_shift_seconds integer NOT NULL DEFAULT 0,
    ADD CONSTRAINT media_items_capture_shift_check
        CHECK (capture_shift_seconds = 0 OR captured_at IS NOT NULL);
