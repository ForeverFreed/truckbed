-- Phase 4: account extras. Email addresses, invite links, one-time email links (verify,
-- password reset), two-step sign-in (TOTP with recovery codes, passkeys).

-- Optional address for password resets and invitations. Only a verified address receives
-- reset links. Unique when set (case-insensitive).
ALTER TABLE users ADD COLUMN email TEXT COLLATE NOCASE;
ALTER TABLE users ADD COLUMN email_verified INTEGER NOT NULL DEFAULT 0;
-- The user handle passkeys are registered under (a UUID), created with the first passkey.
ALTER TABLE users ADD COLUMN webauthn_id TEXT;
-- Signed up while confirmation emails are required, and hasn't confirmed yet: can't sign in.
ALTER TABLE users ADD COLUMN awaiting_email INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX users_email ON users (email) WHERE email IS NOT NULL;
CREATE UNIQUE INDEX users_webauthn_id ON users (webauthn_id) WHERE webauthn_id IS NOT NULL;

-- Invite links made by admins. Only the SHA-256 of the link's token is stored.
CREATE TABLE invites (
    id             INTEGER PRIMARY KEY,
    token_hash     BLOB    NOT NULL UNIQUE,
    created_by     INTEGER REFERENCES users (id) ON DELETE SET NULL,
    email          TEXT,                         -- address it was sent to, if any
    note           TEXT    NOT NULL DEFAULT '',
    all_libraries  INTEGER NOT NULL DEFAULT 1,
    library_ids    TEXT    NOT NULL DEFAULT '[]',  -- JSON array of library ids
    max_uses       INTEGER NOT NULL DEFAULT 1,
    uses           INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL,
    expires_at     INTEGER NOT NULL
);

-- One-time links sent by email: 'verify_email' (confirms `email`) and 'reset_password'.
CREATE TABLE email_tokens (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    purpose     TEXT    NOT NULL,
    token_hash  BLOB    NOT NULL UNIQUE,
    email       TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL
);
CREATE INDEX email_tokens_user ON email_tokens (user_id, purpose);

-- Authenticator-app codes (RFC 6238). `enabled_at` is NULL until the first code confirms
-- the setup. `last_step` stops a code being used twice.
CREATE TABLE user_totp (
    user_id     INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    secret      BLOB    NOT NULL,
    created_at  INTEGER NOT NULL,
    enabled_at  INTEGER,
    last_step   INTEGER NOT NULL DEFAULT 0
);

-- Single-use recovery codes for when the authenticator is lost (SHA-256 of each code).
CREATE TABLE recovery_codes (
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash  BLOB    NOT NULL,
    used_at    INTEGER,
    PRIMARY KEY (user_id, code_hash)
);

-- Passkeys (WebAuthn). `credential` is the server library's JSON for the credential: public
-- key, counter, flags. `rp_id` is the host name it was registered on.
CREATE TABLE passkeys (
    id             INTEGER PRIMARY KEY,
    user_id        INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    credential_id  BLOB    NOT NULL UNIQUE,
    rp_id          TEXT    NOT NULL,
    name           TEXT    NOT NULL,
    credential     TEXT    NOT NULL,
    created_at     INTEGER NOT NULL,
    last_used_at   INTEGER
);
CREATE INDEX passkeys_user ON passkeys (user_id);
