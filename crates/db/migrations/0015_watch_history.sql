-- Watch history: one row per playback that was watched long enough
-- (`playback.history_min_seconds`). A row keeps what was played by name, so it outlives the
-- title: `item_id` and `series_id` go NULL when the title leaves the library.
CREATE TABLE watch_history (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id          INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    item_id          INTEGER REFERENCES items (id) ON DELETE SET NULL,
    -- What was played, as it was then: `movie` or `episode`, and its title.
    kind             TEXT    NOT NULL CHECK (kind IN ('movie', 'episode')),
    title            TEXT    NOT NULL,
    -- An episode's series, season and episode numbers.
    series_id        INTEGER REFERENCES items (id) ON DELETE SET NULL,
    series_title     TEXT,
    season_number    INTEGER,
    episode_number   INTEGER,
    -- Unix ms. `ended_at` moves on while the playback runs.
    started_at       INTEGER NOT NULL,
    ended_at         INTEGER NOT NULL,
    -- Time spent playing (not paused or buffering).
    played_ms        INTEGER NOT NULL DEFAULT 0,
    position_ms      INTEGER,
    -- The heaviest way the playback was streamed: transcode over remux over direct.
    play_method      TEXT    NOT NULL CHECK (play_method IN ('direct', 'remux', 'transcode')),
    device           TEXT    NOT NULL DEFAULT '',
    client           TEXT    NOT NULL DEFAULT '',
    address          TEXT,
    -- Times the player ran out of data after it had started playing.
    buffering_count  INTEGER NOT NULL DEFAULT 0,
    -- Average bits per second of what was sent, weighted by playing time; NULL if unknown.
    bitrate          INTEGER
);

-- A user's history, newest first (by id: the index ends with the rowid), and their statistics.
CREATE INDEX watch_history_user ON watch_history (user_id);
-- Most played and every account's totals over a period.
CREATE INDEX watch_history_started ON watch_history (started_at);
-- The SET NULL when a title leaves the library.
CREATE INDEX watch_history_item ON watch_history (item_id);
CREATE INDEX watch_history_series ON watch_history (series_id);
