-- Track D3: per-user preferences, image placeholder colours, and a key/value table for
-- one-off data upgrades (e.g. recomputing sort keys when their rules change).

-- '#rrggbb' average colour of the image, shown while it loads (DESIGN.md §7.1). NULL until
-- computed; the metadata service backfills it.
ALTER TABLE item_images ADD COLUMN color TEXT;

-- One JSON document per user (UI preferences; DESIGN.md §10/§11). The server validates its
-- shape (crates/api dto UserPreferences), so unknown keys never accumulate.
CREATE TABLE user_preferences (
    user_id     INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    data        TEXT    NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE meta (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);

-- Filters on file facts (resolution, codec, size) look files up by item.
CREATE INDEX IF NOT EXISTS media_streams_kind ON media_streams(file_id, kind);
