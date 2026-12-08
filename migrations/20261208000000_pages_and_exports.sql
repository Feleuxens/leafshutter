-- --- Pages --------------------------------------------------------------------

-- Pages an admin writes (#83): a legal notice, a privacy policy, an "About"
-- page. Shown at /p/{slug}. Title and Markdown text per UI language:
-- {"en": "Legal notice", "de": "Impressum"}. A new instance has none.
CREATE TABLE pages (
    id          uuid PRIMARY KEY,
    slug        text NOT NULL UNIQUE
                CHECK (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$' AND length(slug) <= 80),
    titles      jsonb NOT NULL CHECK (jsonb_typeof(titles) = 'object' AND titles <> '{}'),
    -- Markdown, rendered without raw HTML.
    bodies      jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(bodies) = 'object'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

-- A renamed page keeps its old address as a redirect, like albums and
-- profiles.
ALTER TABLE redirects ADD COLUMN page_id uuid REFERENCES pages (id) ON DELETE CASCADE;
ALTER TABLE redirects DROP CONSTRAINT redirects_target_kind_check;
ALTER TABLE redirects ADD CONSTRAINT redirects_target_kind_check
    CHECK (target_kind IN ('album', 'user', 'page'));
ALTER TABLE redirects ADD CONSTRAINT redirects_page_check
    CHECK (target_kind <> 'page' OR page_id IS NOT NULL);
CREATE INDEX redirects_page_idx ON redirects (page_id);

-- --- Data exports -------------------------------------------------------------

-- A user's data as one ZIP file (#91): their albums with the originals and
-- a JSON file per album, their photos without an album, and their account.
-- A user asks for it in their profile, an admin for any user. The worker
-- builds it (job `export_user_data`); it can be downloaded by the user and
-- by admins for seven days, then the worker deletes it. Purging a photo of
-- the user deletes their exports too, since they hold its original.
CREATE TABLE user_exports (
    id                 uuid PRIMARY KEY,
    -- In API paths: 10 random base62 characters from a CSPRNG.
    short_id           text NOT NULL UNIQUE CHECK (short_id ~ '^[0-9A-Za-z]{10}$'),
    -- Whose data it holds.
    user_id            uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Who asked for it: the user, or an admin. They get the email.
    requested_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    state              text NOT NULL DEFAULT 'building'
                       CHECK (state IN ('building', 'ready', 'failed')),
    progress           real NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 1),
    -- Photos and videos in it, once it is ready.
    item_count         integer NOT NULL DEFAULT 0,
    byte_size          bigint CHECK (byte_size >= 0),
    storage_target_id  uuid REFERENCES storage_targets (id),
    storage_path       text,
    error              text,
    created_at         timestamptz NOT NULL DEFAULT now(),
    finished_at        timestamptz,
    -- Seven days after it is ready; the worker deletes it afterwards.
    expires_at         timestamptz,
    CHECK ((storage_target_id IS NULL) = (storage_path IS NULL)),
    CHECK (state <> 'ready' OR (storage_path IS NOT NULL AND expires_at IS NOT NULL))
);

CREATE INDEX user_exports_user_idx ON user_exports (user_id, created_at);
-- One export at a time per user.
CREATE UNIQUE INDEX user_exports_one_building ON user_exports (user_id)
    WHERE state = 'building';
