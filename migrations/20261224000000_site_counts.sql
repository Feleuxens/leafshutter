-- --- Site statistics ----------------------------------------------------------

-- Numbers per day for the whole site: the bot check, pages that aren't
-- albums, search engine crawlers and kinds of devices. Like album_counts and
-- media_counts, never anything about who caused them. The kinds are listed in
-- crates/server/src/counters.rs.
CREATE TABLE site_counts (
    day   date NOT NULL,
    kind  text NOT NULL CHECK (kind IN (
        'check_asked', 'check_solved', 'check_rejected',
        'page_home', 'page_category', 'page_tag', 'page_profile', 'page_search', 'page_custom',
        'crawler_google', 'crawler_bing',
        'device_phone', 'device_tablet', 'device_desktop')),
    count integer NOT NULL DEFAULT 0,
    PRIMARY KEY (day, kind)
);

-- Where visitors came from, only while the setting counts.sources is on: the
-- address of the page that linked here without scheme, query and fragment.
-- Empty: other sources, which are only counted. Never linked to an album.
CREATE TABLE source_counts (
    day    date NOT NULL,
    source text NOT NULL CHECK (length(source) <= 300 AND source !~ '[?#]'),
    count  integer NOT NULL DEFAULT 0,
    PRIMARY KEY (day, source)
);
