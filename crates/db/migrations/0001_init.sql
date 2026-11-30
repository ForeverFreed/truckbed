-- Nitrate initial schema.
--
-- Times are INTEGER unix milliseconds (UTC). IDs are INTEGER rowids.
-- `kind` columns are validated in Rust rather than with CHECK constraints, so new kinds
-- (music, books; PLAN.md §0) don't need SQLite table rebuilds.

CREATE TABLE users (
    id             INTEGER PRIMARY KEY,
    username       TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    display_name   TEXT    NOT NULL,
    password_hash  TEXT    NOT NULL,
    role           TEXT    NOT NULL,              -- 'admin' | 'user'
    all_libraries  INTEGER NOT NULL DEFAULT 1,    -- access to every library, incl. future ones
    disabled       INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
);

CREATE TABLE sessions (
    id            INTEGER PRIMARY KEY,
    user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash    BLOB    NOT NULL UNIQUE,         -- SHA-256 of the bearer token
    device_name   TEXT    NOT NULL,
    client        TEXT    NOT NULL,
    created_at    INTEGER NOT NULL,
    last_seen_at  INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL
);
CREATE INDEX sessions_user ON sessions(user_id);

CREATE TABLE libraries (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL,
    kind          TEXT    NOT NULL,                -- 'movies' | 'shows'
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    last_scan_at  INTEGER
);

CREATE TABLE library_paths (
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    path        TEXT    NOT NULL,
    PRIMARY KEY (library_id, path)
);

CREATE TABLE user_library_access (
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, library_id)
);

-- Generic item tree: movie | series > season > episode (later: artist > album > track, ...).
CREATE TABLE items (
    id                     INTEGER PRIMARY KEY,
    library_id             INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    parent_id              INTEGER REFERENCES items(id) ON DELETE CASCADE,
    kind                   TEXT    NOT NULL,
    -- Stable identity within a library, e.g. 'movie:/media/Movies/Alien (1979)',
    -- 'season:<series id>:1'. Rescans match on it.
    identity               TEXT    NOT NULL,
    title                  TEXT    NOT NULL,
    sort_title             TEXT    NOT NULL,
    original_title         TEXT,
    year                   INTEGER,
    index_number           INTEGER,                -- season number / episode number
    index_number_end       INTEGER,                -- multi-episode files: S01E01-E02
    overview               TEXT,
    tagline                TEXT,
    premiere_date          TEXT,                   -- YYYY-MM-DD
    runtime_ms             INTEGER,
    community_rating       REAL,
    official_rating        TEXT,
    genres                 TEXT    NOT NULL DEFAULT '[]',   -- JSON array of strings
    studios                TEXT    NOT NULL DEFAULT '[]',   -- JSON array of strings
    path                   TEXT,                   -- folder (movie/series/season) on disk
    metadata_refreshed_at  INTEGER,
    missing_since          INTEGER,                -- files vanished; kept for a grace period
    created_at             INTEGER NOT NULL,
    updated_at             INTEGER NOT NULL,
    UNIQUE (library_id, identity)
);
CREATE INDEX items_browse   ON items(library_id, kind, sort_title);
CREATE INDEX items_children ON items(parent_id, index_number);
CREATE INDEX items_added    ON items(library_id, created_at);

CREATE TABLE item_external_ids (
    item_id   INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    provider  TEXT    NOT NULL,                    -- 'tmdb' | 'imdb' | 'tvdb' | ...
    value     TEXT    NOT NULL,
    PRIMARY KEY (item_id, provider)
);

CREATE TABLE item_images (
    item_id     INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL,                  -- 'poster' | 'backdrop' | 'thumb' | 'logo'
    path        TEXT    NOT NULL,                  -- absolute path of the image file
    source      TEXT    NOT NULL,                  -- 'local' | 'tmdb' | ...
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (item_id, kind)
);

CREATE TABLE media_files (
    id            INTEGER PRIMARY KEY,
    item_id       INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    path          TEXT    NOT NULL UNIQUE,
    size          INTEGER NOT NULL,
    mtime_ms      INTEGER NOT NULL,
    container     TEXT,
    duration_ms   INTEGER,
    bitrate       INTEGER,
    probed_at     INTEGER,
    probe_error   TEXT,
    keyframes     BLOB,                            -- little-endian i64 ms, ascending
    keyframes_at  INTEGER,
    missing_since INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);
CREATE INDEX media_files_item ON media_files(item_id);

CREATE TABLE media_streams (
    file_id          INTEGER NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    stream_index     INTEGER NOT NULL,
    kind             TEXT    NOT NULL,             -- 'video' | 'audio' | 'subtitle' | 'attachment' | 'data'
    codec            TEXT,
    profile          TEXT,
    language         TEXT,
    title            TEXT,
    is_default       INTEGER NOT NULL DEFAULT 0,
    is_forced        INTEGER NOT NULL DEFAULT 0,
    is_hearing_impaired INTEGER NOT NULL DEFAULT 0,
    width            INTEGER,
    height           INTEGER,
    frame_rate       REAL,
    pix_fmt          TEXT,
    bit_depth        INTEGER,
    color_primaries  TEXT,
    color_transfer   TEXT,
    hdr              TEXT,                         -- 'hdr10' | 'hlg' | 'dolby_vision' | NULL
    channels         INTEGER,
    channel_layout   TEXT,
    sample_rate      INTEGER,
    bitrate          INTEGER,
    PRIMARY KEY (file_id, stream_index)
);

CREATE TABLE external_subtitles (
    id                  INTEGER PRIMARY KEY,
    file_id             INTEGER NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    path                TEXT    NOT NULL UNIQUE,
    codec               TEXT    NOT NULL,          -- 'srt' | 'ass' | 'vtt' | ...
    language            TEXT,
    is_forced           INTEGER NOT NULL DEFAULT 0,
    is_hearing_impaired INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE user_item_data (
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id         INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    position_ms     INTEGER NOT NULL DEFAULT 0,
    played          INTEGER NOT NULL DEFAULT 0,
    play_count      INTEGER NOT NULL DEFAULT 0,
    last_played_at  INTEGER,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (user_id, item_id)
);
CREATE INDEX user_item_data_resume ON user_item_data(user_id, last_played_at);
