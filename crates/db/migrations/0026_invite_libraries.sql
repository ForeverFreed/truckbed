-- An invite's own library list, as rows like an account's (`user_library_access`): deleting a
-- library takes it off the list, so the invite keeps working.
CREATE TABLE invite_library_access (
    invite_id   INTEGER NOT NULL REFERENCES invites (id) ON DELETE CASCADE,
    library_id  INTEGER NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    PRIMARY KEY (invite_id, library_id)
);
CREATE INDEX invite_library_access_library ON invite_library_access (library_id);

INSERT OR IGNORE INTO invite_library_access (invite_id, library_id)
SELECT invites.id, libraries.id
FROM invites
JOIN json_each(CASE WHEN json_valid(invites.library_ids) THEN invites.library_ids ELSE '[]' END) listed
JOIN libraries ON libraries.id = listed.value;

ALTER TABLE invites DROP COLUMN library_ids;

-- A role that always sees every library takes no list of an account's own, so its invites
-- can't give one.
UPDATE invites SET library_access = 'role'
WHERE role_id IN (SELECT id FROM roles WHERE builtin = 'admin' OR manage_libraries = 1);
