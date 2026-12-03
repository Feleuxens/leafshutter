-- Each album's effective settings, stored so a media request needs one
-- indexed query instead of walking up the album tree. Computed from the rules
-- in crates/core by the server whenever a level, parent, password or trash
-- state changes (albums::refresh_effective), and for all albums after
-- migrations. The defaults fail closed: an album not yet computed is private.
ALTER TABLE albums
    ADD COLUMN effective_visibility text NOT NULL DEFAULT 'private'
        CHECK (effective_visibility IN ('public', 'unlisted', 'private')),
    -- When effectively unlisted: the album whose secret opens this one.
    ADD COLUMN effective_secret_album uuid REFERENCES albums (id) ON DELETE SET NULL,
    -- A password is set on this album or an ancestor.
    ADD COLUMN effective_locked boolean NOT NULL DEFAULT true,
    -- This album or an ancestor is in the trash.
    ADD COLUMN effective_trashed boolean NOT NULL DEFAULT true;
