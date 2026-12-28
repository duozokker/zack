SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- Projects that nobody touched step aside. The clock starts with this release, so the first day
-- archives nothing.
ALTER TABLE workspaces ADD COLUMN quiet_from timestamptz NOT NULL DEFAULT now();
-- When the sweep archived a project. Only those come back by themselves. A person who archives or
-- restores one clears it.
ALTER TABLE projects ADD COLUMN quiet_at timestamptz;
-- The sweep asks what happened within two weeks, not ever.
CREATE INDEX audit_recent ON audit_events(workspace_id,created_at);
