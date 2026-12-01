-- Profile pictures (DESIGN.md §11, My settings > Profile). The server re-encodes every upload
-- to a small square JPEG, so this holds a few KB per user, never the original file.
CREATE TABLE user_avatars (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    image BLOB NOT NULL,
    updated_at INTEGER NOT NULL
);
