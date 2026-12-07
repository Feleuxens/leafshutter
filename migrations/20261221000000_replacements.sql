-- Replacing a photo or video (#35). The uploaded file waits as a
-- 'replacement' while the worker checks it and makes its derivatives; the
-- item keeps showing its current version meanwhile. Once everything is
-- made, the replacement becomes the original of the next version in one
-- transaction, and the previous original and its derivatives are deleted.
-- An item has at most one replacement: a newer upload supersedes it.

ALTER TABLE media_files DROP CONSTRAINT media_files_role_check;
ALTER TABLE media_files ADD CONSTRAINT media_files_role_check CHECK (role IN
    ('original', 'derivative', 'poster', 'playlist', 'segment', 'download', 'replacement'));
CREATE UNIQUE INDEX media_files_single_replacement ON media_files (item_id)
    WHERE role = 'replacement';
