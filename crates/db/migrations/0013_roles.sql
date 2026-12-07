-- Named, configurable roles. Every account has exactly one. A role holds its users' library
-- access, whether they see file details, and which parts of the server they may manage.

CREATE TABLE roles (
    id                INTEGER PRIMARY KEY,
    name              TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    -- 'admin' | 'default' for the two roles every server has; NULL for roles an admin made.
    builtin           TEXT    UNIQUE CHECK (builtin IN ('admin', 'default')),
    all_libraries     INTEGER NOT NULL DEFAULT 1,   -- every library, incl. future ones
    file_details      INTEGER NOT NULL DEFAULT 1,   -- size, bitrate, codecs are shown
    manage_users      INTEGER NOT NULL DEFAULT 0,
    manage_libraries  INTEGER NOT NULL DEFAULT 0,
    manage_settings   INTEGER NOT NULL DEFAULT 0,
    manage_plugins    INTEGER NOT NULL DEFAULT 0,
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL
);

-- A role's libraries; only read when its `all_libraries` is 0.
CREATE TABLE role_library_access (
    role_id     INTEGER NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    library_id  INTEGER NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    PRIMARY KEY (role_id, library_id)
);
CREATE INDEX role_library_access_library ON role_library_access (library_id);

INSERT INTO roles (name, builtin, all_libraries, file_details, manage_users, manage_libraries,
    manage_settings, manage_plugins, created_at, updated_at)
VALUES
    ('Admin', 'admin', 1, 1, 1, 1, 1, 1,
        CAST(strftime('%s', 'now') AS INTEGER) * 1000, CAST(strftime('%s', 'now') AS INTEGER) * 1000),
    ('User', 'default', 1, 1, 0, 0, 0, 0,
        CAST(strftime('%s', 'now') AS INTEGER) * 1000, CAST(strftime('%s', 'now') AS INTEGER) * 1000);

-- Accounts. SQLite can't add a NOT NULL column that references another table, and rebuilding
-- `users` would delete the rows that cascade from it, so `role_id` is added nullable, filled
-- in for every row, and kept non-null by the triggers below.
ALTER TABLE users ADD COLUMN role_id INTEGER REFERENCES roles (id) ON DELETE RESTRICT;
-- 'role': the role's libraries. 'role_plus': those plus the user's `user_library_access`
-- rows. 'own': only those rows.
ALTER TABLE users ADD COLUMN library_access TEXT NOT NULL DEFAULT 'role'
    CHECK (library_access IN ('role', 'role_plus', 'own'));

UPDATE users SET role_id = (SELECT id FROM roles WHERE builtin = 'admin') WHERE role = 'admin';
UPDATE users SET role_id = (SELECT id FROM roles WHERE builtin = 'default') WHERE role_id IS NULL;
-- The default role has every library, so 'role' keeps what an all-libraries user saw, and
-- 'own' keeps a restricted user on their list. Admins saw everything whatever their flag said.
UPDATE users SET library_access = 'own' WHERE all_libraries = 0 AND role <> 'admin';

ALTER TABLE users DROP COLUMN role;
ALTER TABLE users DROP COLUMN all_libraries;
CREATE INDEX users_role ON users (role_id);

CREATE TRIGGER users_role_required_insert BEFORE INSERT ON users
WHEN NEW.role_id IS NULL
BEGIN
    SELECT RAISE(ABORT, 'users.role_id must be set');
END;
CREATE TRIGGER users_role_required_update BEFORE UPDATE OF role_id ON users
WHEN NEW.role_id IS NULL
BEGIN
    SELECT RAISE(ABORT, 'users.role_id must be set');
END;

-- Invites name the role their accounts get, and carry library access the way accounts do
-- (`library_ids` stays the invite's own list).
ALTER TABLE invites ADD COLUMN role_id INTEGER REFERENCES roles (id) ON DELETE RESTRICT;
ALTER TABLE invites ADD COLUMN library_access TEXT NOT NULL DEFAULT 'role'
    CHECK (library_access IN ('role', 'role_plus', 'own'));
UPDATE invites SET role_id = (SELECT id FROM roles WHERE builtin = 'default');
UPDATE invites SET library_access = 'own' WHERE all_libraries = 0;
ALTER TABLE invites DROP COLUMN all_libraries;
CREATE INDEX invites_role ON invites (role_id);

CREATE TRIGGER invites_role_required_insert BEFORE INSERT ON invites
WHEN NEW.role_id IS NULL
BEGIN
    SELECT RAISE(ABORT, 'invites.role_id must be set');
END;
CREATE TRIGGER invites_role_required_update BEFORE UPDATE OF role_id ON invites
WHEN NEW.role_id IS NULL
BEGIN
    SELECT RAISE(ABORT, 'invites.role_id must be set');
END;
