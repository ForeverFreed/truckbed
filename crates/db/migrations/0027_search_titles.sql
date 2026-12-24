-- What searches look for a title's text in: the title without case and accents, which SQLite
-- can't fold itself (LIKE and NOCASE know A-Z only). NULL until the server has computed it at
-- startup; searches use the title itself then.
ALTER TABLE items ADD COLUMN search_title TEXT;
