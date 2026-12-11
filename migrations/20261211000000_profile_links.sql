-- --- Profile links ------------------------------------------------------------

-- A profile shows a list of links instead of one website: each with an
-- address (https://, http:// or mailto:), an optional label, an optional icon
-- and whether only the icon shows. The server checks every entry; see
-- crates/server/src/api/profile.rs.
-- [personal]
ALTER TABLE users ADD COLUMN links jsonb NOT NULL DEFAULT '[]'
    CHECK (jsonb_typeof(links) = 'array');

-- The website becomes the first link, shown as before: the address as text.
UPDATE users SET links = jsonb_build_array(jsonb_build_object('url', website))
    WHERE website IS NOT NULL AND website <> '';

ALTER TABLE users DROP COLUMN website;
