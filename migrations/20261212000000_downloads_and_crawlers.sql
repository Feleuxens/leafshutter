-- Downloads (#56), full resolution on request (#112), and search engines
-- (#95).

-- What visitors may download from an album: nothing, the web size, or full
-- resolution. Off for every album until the photographer chooses.
ALTER TABLE albums ADD COLUMN downloads text NOT NULL DEFAULT 'off'
    CHECK (downloads IN ('off', 'web', 'full'));

-- Whether search engines may index the album. NULL: the site's default.
ALTER TABLE albums ADD COLUMN search_engines boolean;

-- Files made for downloads on their first request, kept until the photo or
-- what they depend on changes. `size` says which download it is
-- ('original', 'jpeg', 'web'); `download_key` what it was made for (the
-- metadata the album showed), so a changed policy makes a new one.
ALTER TABLE media_files DROP CONSTRAINT media_files_role_check;
ALTER TABLE media_files ADD CONSTRAINT media_files_role_check CHECK (role IN
    ('original', 'derivative', 'poster', 'playlist', 'segment', 'download'));
ALTER TABLE media_files ADD COLUMN download_key text;
ALTER TABLE media_files ADD CONSTRAINT media_files_download_keyed
    CHECK ((role = 'download') = (download_key IS NOT NULL));
CREATE INDEX media_files_download_idx ON media_files (item_id, size, download_key)
    WHERE role = 'download';

-- The published IP ranges of search engine crawlers, refreshed daily by the
-- worker. A request counts as a crawler only from these addresses; a user
-- agent alone proves nothing.
CREATE TABLE crawler_ranges (
    engine      text NOT NULL CHECK (engine IN ('google', 'bing')),
    network     cidr NOT NULL,
    fetched_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (engine, network)
);
