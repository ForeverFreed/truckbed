-- Default audio and subtitle languages for a role's accounts. Each is NULL for no default.
-- Languages are ISO 639-2/B codes (`eng`, `ger`); the mode is `off`, `always` or
-- `audio_differs` (truckbed_core::language::SubtitleMode).
ALTER TABLE roles ADD COLUMN audio_language TEXT;
ALTER TABLE roles ADD COLUMN subtitle_language TEXT;
ALTER TABLE roles ADD COLUMN subtitle_mode TEXT;
