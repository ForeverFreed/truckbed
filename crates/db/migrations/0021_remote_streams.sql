-- Remote streams (docs/decisions.md#local-and-remote-networks): how many playbacks from
-- outside the local networks one account of the role may run at once. 0: no limit, which
-- every existing role keeps, the built-in Admin role always.
ALTER TABLE roles ADD COLUMN remote_streams INTEGER NOT NULL DEFAULT 0 CHECK (remote_streams >= 0);
