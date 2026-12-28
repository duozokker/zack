SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- Projects that nobody touched step aside. The clock starts when a project came here, whatever date
-- an import gave it. For those that are here it starts now, so the first day archives nothing.
ALTER TABLE projects ADD COLUMN quiet_from timestamptz NOT NULL DEFAULT now();
-- The question to an owner about more than half of the projects at once, while it is open and after a
-- no. A yes is used up by the sweep that reads it.
ALTER TABLE workspaces ADD COLUMN quiet_ask uuid;
-- When the sweep archived a project. Only those come back by themselves. A person who archives or
-- restores one clears it.
ALTER TABLE projects ADD COLUMN quiet_at timestamptz;
-- The sweep asks what happened within two weeks, not ever.
CREATE INDEX audit_recent ON audit_events(workspace_id,created_at);
