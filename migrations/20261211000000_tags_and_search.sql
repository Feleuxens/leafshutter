-- Tags (#99) and search (#97).

-- --- Tags ---------------------------------------------------------------------

-- What's in a photo ("Finish", "Long jump"), added by editors; and the
-- camera and lens, added automatically from the metadata. Automatic tags are
-- shown only where the album's metadata policy shows the camera or the lens:
-- `kind` is the name of that field in the policy (see crates/core, tags).
CREATE TABLE tags (
    id          uuid PRIMARY KEY,
    -- Page URL: /t/{slug}.
    slug        text NOT NULL UNIQUE
                CHECK (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$' AND length(slug) <= 80),
    -- [metadata]
    name        text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    kind        text NOT NULL CHECK (kind IN ('manual', 'camera', 'lens')),
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE media_item_tags (
    item_id  uuid NOT NULL REFERENCES media_items (id) ON DELETE CASCADE,
    tag_id   uuid NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, tag_id)
);

CREATE INDEX media_item_tags_tag_idx ON media_item_tags (tag_id, item_id);

-- The camera and lens names that lead to an automatic tag. A renamed tag
-- keeps its sources, and merging moves them, so the next photo from the
-- same lens finds the tag an admin chose instead of making the old
-- spelling again.
CREATE TABLE tag_sources (
    kind    text NOT NULL CHECK (kind IN ('camera', 'lens')),
    -- The normalized name from the metadata, as crates/core makes it.
    source  text NOT NULL,
    tag_id  uuid NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (kind, source)
);

CREATE INDEX tag_sources_tag_idx ON tag_sources (tag_id);

-- Camera and lens tags for the photos uploaded before tags existed: the
-- worker makes them (job kind refresh_tags, crates/server/src/tags.rs).
INSERT INTO jobs (id, kind, payload)
SELECT gen_random_uuid(), 'refresh_tags', '{}' WHERE EXISTS (SELECT 1 FROM media_items);

-- --- Search -------------------------------------------------------------------

-- Both are trusted extensions: the database owner may create them.
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS unaccent;

-- unaccent() depends on a dictionary that could change, so PostgreSQL marks
-- it STABLE, and indexes need IMMUTABLE. This wrapper names the dictionary
-- and promises that it doesn't change. Lower case, without accents: what
-- search compares on both sides ("Müller" and "Muller" become "muller").
CREATE FUNCTION search_text(text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    RETURN lower(unaccent('unaccent'::regdictionary, $1));

-- Photo and album titles and descriptions: full text (words and prefixes)
-- and trigrams (typos, parts of words).
CREATE INDEX media_items_search_fts ON media_items
    USING gin (to_tsvector('simple', search_text(title || ' ' || description)));
CREATE INDEX media_items_search_trgm ON media_items
    USING gin (search_text(title || ' ' || description) gin_trgm_ops);
CREATE INDEX albums_search_fts ON albums
    USING gin (to_tsvector('simple', search_text(title || ' ' || description)));
CREATE INDEX albums_search_trgm ON albums
    USING gin (search_text(title || ' ' || description) gin_trgm_ops);
CREATE INDEX tags_search_trgm ON tags USING gin (search_text(name) gin_trgm_ops);
