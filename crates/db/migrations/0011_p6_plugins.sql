-- Phase 6: plugins. The plugin files live in the plugins folder; this is what the server
-- knows about each one and what an admin allowed it to do.
CREATE TABLE plugins (
    id          TEXT    PRIMARY KEY,          -- the manifest's id
    version     TEXT    NOT NULL,             -- version of the file last loaded
    manifest    TEXT    NOT NULL,             -- that file's manifest (JSON)
    enabled     INTEGER NOT NULL DEFAULT 0,
    -- Capabilities an admin approved (JSON, the manifest's `capabilities` shape). A plugin
    -- runs only while it asks for nothing beyond these.
    granted     TEXT    NOT NULL DEFAULT '{}',
    last_error  TEXT,
    installed_at INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

-- Each plugin's key-value storage (capability `storage`).
CREATE TABLE plugin_storage (
    plugin_id  TEXT NOT NULL REFERENCES plugins (id) ON DELETE CASCADE,
    key        TEXT NOT NULL,
    value      BLOB NOT NULL,
    PRIMARY KEY (plugin_id, key)
);
