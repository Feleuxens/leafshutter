-- Each pause of an import, as [start, end] pairs of timestamps
-- ([["2026-12-06T10:00:00Z", "2026-12-06T10:20:00Z"]]), so the time per
-- kind of file leaves out only the pauses that fell within it.
ALTER TABLE imports ADD COLUMN pauses jsonb NOT NULL DEFAULT '[]'
    CHECK (jsonb_typeof(pauses) = 'array');
