SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5s';

-- The GitHub App a workspace registered with one button. The envelope holds its private key and
-- its webhook secret, sealed like every other stored credential. It goes when the app is
-- disconnected, the row stays as the record of who connected it.
CREATE TABLE github_apps (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,id),
    app_id bigint NOT NULL CHECK (app_id > 0),
    slug text NOT NULL,
    account text NOT NULL,
    connected_by uuid NOT NULL,
    FOREIGN KEY (workspace_id,connected_by) REFERENCES actors(workspace_id,id),
    key_epoch bigint,
    envelope bytea[],
    -- Counts the lookups at GitHub, so that a slow older answer never overwrites a newer one.
    lookups bigint NOT NULL DEFAULT 0,
    trouble text CHECK (trouble IN ('refused','gone')),
    last_event_at timestamptz,
    ended_at timestamptz,
    CHECK ((ended_at IS NULL) = (envelope IS NOT NULL) AND (ended_at IS NULL) = (key_epoch IS NOT NULL))
);
CREATE UNIQUE INDEX github_app ON github_apps(workspace_id) WHERE ended_at IS NULL;
ALTER TABLE github_apps ENABLE ROW LEVEL SECURITY;
ALTER TABLE github_apps FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON github_apps
    USING (workspace_id=zack_current_workspace()) WITH CHECK (workspace_id=zack_current_workspace());
DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON github_apps TO zack_runtime;
    END IF;
END $$;
