-- Which entry at the metadata provider a title is, and where that came from
-- (docs/decisions.md, Fixing a wrong match). `item_external_ids` holds the ids of the entry
-- whose details an item shows.

-- The entry someone picked by hand. The key allows one for each title.
CREATE TABLE item_picks (
    item_id   INTEGER PRIMARY KEY REFERENCES items (id) ON DELETE CASCADE,
    provider  TEXT    NOT NULL,                    -- 'tmdb'
    value     TEXT    NOT NULL
);

-- The ids in a title's folder or file name, as the last scan read them.
CREATE TABLE item_name_ids (
    item_id   INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    provider  TEXT    NOT NULL,                    -- 'tmdb' | 'imdb' | 'tvdb'
    value     TEXT    NOT NULL,
    PRIMARY KEY (item_id, provider)
);

-- Where a title's entry came from. NULL: it has none, or it was matched before this was kept.
ALTER TABLE items ADD COLUMN match_source TEXT
    CHECK (match_source IN ('hand', 'nfo', 'name', 'search'));

-- The title and year the last scan read from the names on disk. Until the next scan, what is
-- stored stands in for them.
ALTER TABLE items ADD COLUMN scan_title TEXT;
ALTER TABLE items ADD COLUMN scan_year INTEGER;
UPDATE items SET scan_title = title, scan_year = year;
