-- An album's call-to-action button and its texts for search results and
-- link previews (#29). Empty means not set: the button shows only when both
-- its label and its address are set, and the SEO texts fall back to the
-- album's title and description.

ALTER TABLE albums
    ADD COLUMN button_label    text NOT NULL DEFAULT '' CHECK (length(button_label) <= 60),
    -- An http:// or https:// address, checked by the server
    -- (leafshutter_core::links::web_address).
    ADD COLUMN button_url      text NOT NULL DEFAULT ''
                               CHECK (button_url = '' OR button_url ~ '^https?://'),
    ADD COLUMN seo_title       text NOT NULL DEFAULT '' CHECK (length(seo_title) <= 200),
    ADD COLUMN seo_description text NOT NULL DEFAULT '' CHECK (length(seo_description) <= 500);
