-- When each account was last active (docs/decisions.md, Inactive accounts and reset emails).
-- Kept on the account, so signing its devices out doesn't make it look unused. Written with
-- the session's own activity, at most once a minute.
ALTER TABLE users ADD COLUMN last_active_at INTEGER;

-- Upgrade: the most recent activity of the account's remaining devices. An account without
-- any stays NULL, and counts as inactive from when it was made.
UPDATE users
SET last_active_at = (SELECT MAX(s.last_seen_at) FROM sessions s WHERE s.user_id = users.id);
