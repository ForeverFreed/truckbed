-- Themes: custom themes, the server's theme, and what each role lets its accounts pick.
-- A theme is named by a string: a built-in theme's name (`dark`, `aurora`) or `custom-<id>`.

-- Custom themes. AUTOINCREMENT: an id is never used again, so what still names a deleted
-- theme can't end up naming a later one.
CREATE TABLE themes (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    -- JSON object of '#rrggbb' colours (truckbed_core::theme::ThemeColors).
    colors      TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

-- The server's theme: one row. Either `theme`, or with `match_device` the pair that follows
-- the device's light or dark setting.
CREATE TABLE appearance (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    match_device  INTEGER NOT NULL DEFAULT 0,
    theme         TEXT    NOT NULL DEFAULT 'dark',
    dark_theme    TEXT    NOT NULL DEFAULT 'dark',
    light_theme   TEXT    NOT NULL DEFAULT 'light'
);
INSERT INTO appearance (id) VALUES (1);

-- A role's accounts choose their own theme, from every theme or from `role_themes`.
ALTER TABLE roles ADD COLUMN choose_theme INTEGER NOT NULL DEFAULT 1;
ALTER TABLE roles ADD COLUMN all_themes INTEGER NOT NULL DEFAULT 1;

-- The themes a role's accounts may pick; only read when its `all_themes` is 0.
CREATE TABLE role_themes (
    role_id  INTEGER NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    theme    TEXT    NOT NULL,
    PRIMARY KEY (role_id, theme)
);
