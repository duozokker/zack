-- Who belongs to this server: its first owner and the people that owner invites.
SET LOCAL lock_timeout = '10s';
SET LOCAL statement_timeout = '60s';

-- One link, for one person, once. Only its digest is kept. The person exists from the start, so work
-- can be assigned to them before they join. Until then they have no verified_email, and nobody can
-- sign in as them. Without `created_by` the link comes from the machine of the server.
CREATE TABLE invites (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,id),
    actor_id uuid NOT NULL,
    created_by uuid,
    -- The address its owner named. It is theirs once they join.
    email text CHECK (email=lower(email)),
    lookup_digest bytea NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL,
    accepted_at timestamptz,
    revoked_at timestamptz,
    -- The browser that used it. A second press of the same button counts as the first.
    browser_digest bytea,
    FOREIGN KEY (workspace_id,actor_id) REFERENCES actors(workspace_id,id),
    FOREIGN KEY (workspace_id,created_by) REFERENCES actors(workspace_id,id),
    CHECK (accepted_at IS NULL OR revoked_at IS NULL)
);
CREATE UNIQUE INDEX invite_open ON invites(workspace_id,actor_id)
    WHERE accepted_at IS NULL AND revoked_at IS NULL;

ALTER TABLE invites ENABLE ROW LEVEL SECURITY;
ALTER TABLE invites FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON invites USING (workspace_id=zack_current_workspace())
    WITH CHECK (workspace_id=zack_current_workspace());
-- A server finds its own workspace when it starts. It reads the ids and then asks in each one's scope.
CREATE POLICY listing ON workspaces FOR SELECT USING (current_setting('zack.listing',true)='on');

DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON invites TO zack_runtime;
        -- An owner may invite somebody whose address was removed before.
        GRANT DELETE ON removed_logins TO zack_runtime;
    END IF;
END $$;
