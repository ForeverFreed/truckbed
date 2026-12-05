-- An index that starts with each foreign-key column that had none. SQLite looks the child rows
-- up by that column when the parent row is deleted, and the server reads sidecar subtitles by
-- file on item pages, at playback start and during scans.
CREATE INDEX external_subtitles_file    ON external_subtitles (file_id);
CREATE INDEX user_library_access_library ON user_library_access (library_id);
CREATE INDEX user_item_data_item        ON user_item_data (item_id);
CREATE INDEX user_series_tracks_series  ON user_series_tracks (series_id);
CREATE INDEX settings_audit_user        ON settings_audit (user_id);
CREATE INDEX smart_views_library        ON smart_views (library_id);
CREATE INDEX invites_created_by         ON invites (created_by);
