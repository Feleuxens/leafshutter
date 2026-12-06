-- Counters (#100): views, downloads and share-button uses per item and day.
-- Nothing here says who caused a count: no addresses, user agents, cookies or
-- hashes of them. The server collects counts in memory and adds them here
-- every few seconds. Days are those of the site's time zone.

-- An album's own counts: views of its page, downloads of its archive and
-- uses of its share button.
CREATE TABLE album_counts (
    album_id  uuid NOT NULL REFERENCES albums (id) ON DELETE CASCADE,
    day       date NOT NULL,
    views     integer NOT NULL DEFAULT 0,
    downloads integer NOT NULL DEFAULT 0,
    shares    integer NOT NULL DEFAULT 0,
    PRIMARY KEY (album_id, day)
);
CREATE INDEX album_counts_day ON album_counts (day);

-- A photo's or video's counts: views of it (its page or the overlay),
-- single-file downloads and uses of its share button.
CREATE TABLE media_counts (
    item_id   uuid NOT NULL REFERENCES media_items (id) ON DELETE CASCADE,
    day       date NOT NULL,
    views     integer NOT NULL DEFAULT 0,
    downloads integer NOT NULL DEFAULT 0,
    shares    integer NOT NULL DEFAULT 0,
    PRIMARY KEY (item_id, day)
);
CREATE INDEX media_counts_day ON media_counts (day);

-- Whether visitors see each counter in the album: the album's own choice,
-- or NULL to follow the site's (`counts.public_views` and so on).
ALTER TABLE albums ADD COLUMN show_views boolean,
                   ADD COLUMN show_downloads boolean,
                   ADD COLUMN show_shares boolean;
