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
