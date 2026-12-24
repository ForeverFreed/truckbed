-- Files stored as "can't be analyzed" wait to be analyzed again. An error stored here may say
-- nothing about its file (ffprobe not found or too slow, a disk that was away), and only
-- ffprobe's own verdict is stored as one (docs/decisions.md, Only ffprobe's verdict marks a
-- file unreadable): the files ffprobe does refuse get their error back.
UPDATE media_files
SET probed_at = NULL, probe_error = NULL, probe_metadata_at = NULL
WHERE probe_error IS NOT NULL;
