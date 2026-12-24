-- What searches look for a title's text in: the title without case and accents, which SQLite
-- can't fold itself (LIKE and NOCASE know A-Z only). NULL until the server has computed it at
-- startup; searches use the title itself then.
ALTER TABLE items ADD COLUMN search_title TEXT;

-- 1 while a title that has metadata waits to be looked up again. It keeps what it has, and
-- metadata_refreshed_at, until that succeeds.
ALTER TABLE items ADD COLUMN metadata_wanted INTEGER NOT NULL DEFAULT 0;
