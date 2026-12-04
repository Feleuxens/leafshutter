-- Profiles: old usernames keep their profile address working, and avatars
-- are processed by the worker like the site's logo.
ALTER TABLE redirects
    ADD COLUMN user_id uuid REFERENCES users (id) ON DELETE CASCADE,
    DROP CONSTRAINT redirects_target_kind_check,
    ADD CONSTRAINT redirects_target_kind_check CHECK (target_kind IN ('album', 'user')),
    ADD CONSTRAINT redirects_user_check CHECK (target_kind <> 'user' OR user_id IS NOT NULL);

CREATE INDEX redirects_user_idx ON redirects (user_id);

ALTER TABLE users
    -- An uploaded avatar waiting for the worker. The processed avatar is in
    -- avatar_storage_path.
    ADD COLUMN avatar_upload_path text,
    -- Why the last upload couldn't be used.
    ADD COLUMN avatar_error text;
