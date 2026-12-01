-- How many files the last scan of a library couldn't read, analyse or look up (folders that
-- are gone don't count: they're a problem of their own). Shown to admins as a server problem.
ALTER TABLE libraries ADD COLUMN last_scan_failures INTEGER NOT NULL DEFAULT 0;
