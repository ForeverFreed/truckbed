-- Notification destinations (Server -> Notifications): where the server tells its owner what
-- happens, and which events each one wants.

-- AUTOINCREMENT: an id is never used again, so a problem that names a deleted destination
-- can't end up naming a later one.
CREATE TABLE notification_destinations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    -- truckbed_core::model::DestinationKind.
    kind        TEXT    NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1,
    -- JSON array of truckbed_core::model::NotificationEvent names.
    events      TEXT    NOT NULL DEFAULT '[]',
    -- ntfy: the server and the topic.
    server_url  TEXT,
    topic       TEXT,
    -- Telegram: the chat.
    chat_id     TEXT,
    -- Email: the recipient.
    email       TEXT,
    -- Discord's or a webhook's URL, a Telegram bot token, an ntfy access token. The API never
    -- sends it back.
    secret      TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
