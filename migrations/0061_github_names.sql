SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5s';

-- A link that `Z-12` in a branch name or title made, and whether a merge finishes that issue.
-- Links from a reviewed comment have neither.
ALTER TABLE pr_links
    ADD COLUMN by_name boolean NOT NULL DEFAULT false,
    ADD COLUMN closes boolean NOT NULL DEFAULT false;
-- The newest report about each pull request, so that a late older one cannot bring back a title
-- that was changed since. No title and no branch name is stored.
CREATE TABLE github_pulls (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    repo_id bigint NOT NULL,
    number bigint NOT NULL CHECK (number BETWEEN 1 AND 4294967295),
    PRIMARY KEY (workspace_id,repo_id,number),
    opened_at timestamptz NOT NULL,
    reported_at timestamptz NOT NULL
);
ALTER TABLE github_pulls ENABLE ROW LEVEL SECURITY;
ALTER TABLE github_pulls FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON github_pulls
    USING (workspace_id=zack_current_workspace()) WITH CHECK (workspace_id=zack_current_workspace());
DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON github_pulls TO zack_runtime;
    END IF;
END $$;
