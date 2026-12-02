-- Smart views (DESIGN.md §10): a user's saved library views (sort, chips, search and the
-- "More filters" rules), listed in their sidebar. `query` is the API's saved-view JSON; the
-- server validates it on the way in.
CREATE TABLE smart_views (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    library_id  INTEGER NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    query       TEXT    NOT NULL,
    position    INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE INDEX smart_views_user ON smart_views (user_id, position);
