-- Categories group photos across albums ("Athletics", "Portraits"). A
-- photo's effective category is its own; or none, when it is set to have
-- none; otherwise its album's default. Only explicit choices are stored on
-- photos, so changing an album's default changes every photo that inherits
-- it.
CREATE TABLE categories (
    id             uuid PRIMARY KEY,
    -- Page URL: /c/{slug}.
    slug           text NOT NULL UNIQUE
                   CHECK (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$' AND length(slug) <= 80),
    -- Name and description per UI language: {"en": "Running", "de": "Laufen"}.
    names          jsonb NOT NULL CHECK (jsonb_typeof(names) = 'object' AND names <> '{}'),
    descriptions   jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(descriptions) = 'object'),
    -- A photo shown for the category; without one, its newest public photo.
    cover_item_id  uuid REFERENCES media_items (id) ON DELETE SET NULL,
    -- Order of the categories wherever they are listed, ascending.
    position       integer NOT NULL DEFAULT 0,
    created_at     timestamptz NOT NULL DEFAULT now()
);

-- Deleting a category: albums lose their default, photos go back to their
-- album's.
ALTER TABLE albums ADD COLUMN default_category_id uuid REFERENCES categories (id) ON DELETE SET NULL;
ALTER TABLE media_items ADD COLUMN category_id uuid REFERENCES categories (id) ON DELETE SET NULL;
-- The photo has no category, whatever its album's default.
ALTER TABLE media_items ADD COLUMN category_none boolean NOT NULL DEFAULT false;
ALTER TABLE media_items ADD CONSTRAINT media_items_category_choice
    CHECK (NOT (category_none AND category_id IS NOT NULL));

CREATE INDEX albums_default_category_idx ON albums (default_category_id)
    WHERE default_category_id IS NOT NULL;
CREATE INDEX media_items_category_idx ON media_items (category_id)
    WHERE category_id IS NOT NULL;

-- Categories an import brought over, with their ID in the source, so a
-- second run finds them (like imported_albums).
CREATE TABLE imported_categories (
    category_id  uuid PRIMARY KEY REFERENCES categories (id) ON DELETE CASCADE,
    source       text NOT NULL CHECK (source ~ '^[a-z][a-z0-9_]*$'),
    external_id  text NOT NULL CHECK (length(external_id) BETWEEN 1 AND 200),
    UNIQUE (source, external_id)
);
