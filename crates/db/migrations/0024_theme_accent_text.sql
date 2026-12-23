-- Custom themes gain `accentText`, the accent as text, icons and focus rings
-- (truckbed_core::theme::ThemeColors). A stored theme takes its `accent`, so it looks as it
-- did. Every color is required, so a row without this one would no longer load.
UPDATE themes
SET colors = json_set(colors, '$.accentText', json_extract(colors, '$.accent'))
WHERE json_valid(colors)
  AND json_type(colors) = 'object'
  AND json_type(colors, '$.accent') = 'text'
  AND json_type(colors, '$.accentText') IS NULL;
