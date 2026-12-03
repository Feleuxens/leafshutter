-- Old URLs that keep working: renamed album slugs now, renamed usernames and
-- imported Chevereto links later. A redirect points at its target, not at
-- another path, so redirects never chain.

CREATE TABLE redirects (
    id            uuid PRIMARY KEY,
    -- The old path, for example /a/old-slug.
    old_path      text NOT NULL UNIQUE CHECK (old_path LIKE '/%'),
    target_kind   text NOT NULL CHECK (target_kind IN ('album')),
    album_id      uuid REFERENCES albums (id) ON DELETE CASCADE,
    created_at    timestamptz NOT NULL DEFAULT now(),
    -- Updated when a visitor follows the redirect, so admins can remove
    -- redirects nobody uses.
    last_used_at  timestamptz,
    CHECK (target_kind <> 'album' OR album_id IS NOT NULL)
);

CREATE INDEX redirects_album_idx ON redirects (album_id);
