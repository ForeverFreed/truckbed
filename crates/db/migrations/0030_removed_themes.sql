-- Seven built-in themes are removed (docs/decisions.md, Themes). Whatever is stored under their
-- names is rewritten: a later theme that takes one of the names isn't what was chosen here.
CREATE TEMP TABLE removed_themes (name TEXT PRIMARY KEY);
INSERT INTO removed_themes (name)
VALUES ('graphite'), ('paper'), ('fjord'), ('forest'), ('amber'), ('ember'), ('starfield');

-- The server's theme, and either half of its pair, becomes the default.
UPDATE appearance SET theme = 'dark' WHERE theme IN (SELECT name FROM removed_themes);
UPDATE appearance SET dark_theme = 'dark' WHERE dark_theme IN (SELECT name FROM removed_themes);
UPDATE appearance SET light_theme = 'light' WHERE light_theme IN (SELECT name FROM removed_themes);

-- A role's list loses them, as it loses a custom theme that is deleted.
DELETE FROM role_themes WHERE theme IN (SELECT name FROM removed_themes);

-- An account's own choice, `theme` in its preferences: one that shows a removed theme (either
-- half of a pair, or the one theme) is cleared, so the account wears the server's.
UPDATE user_preferences
SET data = json_set(data, '$.theme', NULL)
WHERE CASE
    WHEN NOT json_valid(data) THEN 0
    WHEN json_extract(data, '$.theme.matchDevice') THEN
        json_extract(data, '$.theme.darkTheme') IN (SELECT name FROM removed_themes)
        OR json_extract(data, '$.theme.lightTheme') IN (SELECT name FROM removed_themes)
    ELSE json_extract(data, '$.theme.theme') IN (SELECT name FROM removed_themes)
END;

-- What is left names one only where the choice doesn't show it: that name becomes the default.
UPDATE user_preferences
SET data = json_set(data, '$.theme.theme', 'dark')
WHERE CASE WHEN json_valid(data) THEN json_extract(data, '$.theme.theme') END
    IN (SELECT name FROM removed_themes);
UPDATE user_preferences
SET data = json_set(data, '$.theme.darkTheme', 'dark')
WHERE CASE WHEN json_valid(data) THEN json_extract(data, '$.theme.darkTheme') END
    IN (SELECT name FROM removed_themes);
UPDATE user_preferences
SET data = json_set(data, '$.theme.lightTheme', 'light')
WHERE CASE WHEN json_valid(data) THEN json_extract(data, '$.theme.lightTheme') END
    IN (SELECT name FROM removed_themes);

DROP TABLE removed_themes;
