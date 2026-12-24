-- Settings are granted per area: a role holds a list of them instead of one switch.

-- The areas a role holds, by `SettingsArea`'s strings. The built-in Admin role holds every area
-- without a row here.
CREATE TABLE role_settings_areas (
    role_id  INTEGER NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    area     TEXT    NOT NULL,
    PRIMARY KEY (role_id, area)
);

-- A role that could manage the settings holds every area there is.
WITH areas (area) AS (
    VALUES ('server'), ('sign_in'), ('email'), ('library'), ('metadata'), ('transcoding'),
        ('playback'), ('plugins'), ('metrics'), ('logs'), ('notifications'), ('appearance')
)
INSERT INTO role_settings_areas (role_id, area)
SELECT roles.id, areas.area FROM roles CROSS JOIN areas
WHERE roles.manage_settings <> 0 AND roles.builtin IS NOT 'admin';

ALTER TABLE roles DROP COLUMN manage_settings;
