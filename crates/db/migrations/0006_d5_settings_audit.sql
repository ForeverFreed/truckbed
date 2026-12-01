-- Who changed which server setting, when (DESIGN.md §11, PLAN.md Phase 5).
-- `changes` is a JSON array of {section, key, from, to}; secret values are already masked.
CREATE TABLE settings_audit (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    user_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    -- Kept so the entry still says who it was after the account is deleted.
    username TEXT NOT NULL,
    -- `save`, `import` or `reset`.
    action TEXT NOT NULL,
    changes TEXT NOT NULL
);

CREATE INDEX settings_audit_at ON settings_audit (at DESC);
