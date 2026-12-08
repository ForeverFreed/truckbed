-- Playlists (docs/decisions.md#playlists): an account's own ordered lists of movies and
-- episodes. A title is in a playlist once; an entry goes when its title leaves the library.

-- Whether a role's accounts have playlists. On for every role, existing ones included.
ALTER TABLE roles ADD COLUMN playlists INTEGER NOT NULL DEFAULT 1;

CREATE TABLE playlists (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX playlists_user ON playlists (user_id);

-- `position` orders a playlist's entries. Positions are unique within a playlist but may
-- have gaps (a removed entry leaves one); they aren't a UNIQUE index, because a move shifts
-- a range of them in one statement.
CREATE TABLE playlist_entries (
    playlist_id  INTEGER NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
    item_id      INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    position     INTEGER NOT NULL,
    added_at     INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, item_id)
);
CREATE INDEX playlist_entries_order ON playlist_entries (playlist_id, position);
CREATE INDEX playlist_entries_item ON playlist_entries (item_id);
