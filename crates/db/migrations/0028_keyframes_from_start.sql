-- Keyframe times count from the file's start time, as ffmpeg's seeks do. An index whose first
-- keyframe is later than 100 ms may have been stored with the start time still in it (files
-- from discs and broadcasts), so it is built again; until then such a file is converted where
-- it could be repackaged. The others are right to within that time and stay: building an index
-- reads the whole file.
--
-- An index is a list of little-endian 64-bit numbers, so the first one is at most 100 when its
-- first byte is and the other seven are zero.
UPDATE media_files
SET keyframes = NULL, keyframes_at = NULL
WHERE length(keyframes) >= 8
  AND (substr(keyframes, 1, 1) > x'64' OR substr(keyframes, 2, 7) <> x'00000000000000');
