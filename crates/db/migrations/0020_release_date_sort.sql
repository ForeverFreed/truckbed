-- Sort by release date replaces sort by year (docs/decisions.md, Library sorting, grouping
-- and Continue watching): the stored views that name the old value take the new one. A
-- document that no longer parses falls back to its defaults as a whole, so every place a
-- library view's sort is kept is converted here.

-- Smart views: `query.sort`.
UPDATE smart_views
SET query = json_set(query, '$.sort', 'release_date')
WHERE json_valid(query) AND json_type(query) = 'object' AND json_extract(query, '$.sort') = 'year';

-- Remembered library views: `libraries.<library id>.sort` in each user's preferences. Only
-- documents whose remembered views are all objects (as the API writes them) are touched.
UPDATE user_preferences
SET data = json_set(data, '$.libraries', json((
    SELECT json_group_object(
        l.key,
        json(CASE WHEN json_extract(l.value, '$.sort') = 'year'
                  THEN json_set(l.value, '$.sort', 'release_date')
                  ELSE l.value END))
    FROM json_each(user_preferences.data, '$.libraries') AS l)))
WHERE json_valid(data)
  AND json_type(data) = 'object'
  AND json_type(data, '$.libraries') = 'object'
  AND NOT EXISTS (SELECT 1 FROM json_each(data, '$.libraries') AS l WHERE l.type != 'object')
  AND EXISTS (SELECT 1 FROM json_each(data, '$.libraries') AS l
              WHERE CASE WHEN l.type = 'object' THEN json_extract(l.value, '$.sort') = 'year'
                         ELSE 0 END);
