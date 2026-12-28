SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5s';

-- What GitHub says the app may see. Its ids never change, names and owners do.
CREATE TABLE github_installations (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    installation_id bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,installation_id),
    account text NOT NULL,
    state text NOT NULL CHECK (state IN ('active','suspended','removed'))
);
-- `connector_id` names the binding to a project, which `connector.save` writes and audits. The
-- status changes run for the person who chose the project, on a connection of their own that has
-- no credential. The connector is saved right after this row, so it is not a foreign key.
CREATE TABLE github_repositories (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    repo_id bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,repo_id),
    installation_id bigint NOT NULL,
    FOREIGN KEY (workspace_id,installation_id) REFERENCES github_installations(workspace_id,installation_id),
    full_name text NOT NULL,
    gone boolean NOT NULL DEFAULT false,
    connector_id uuid,
    actor_id uuid,
    connection_id uuid,
    FOREIGN KEY (workspace_id,connection_id,actor_id) REFERENCES connections(workspace_id,id,actor_id),
    CHECK ((connector_id IS NULL) = (actor_id IS NULL) AND (connector_id IS NULL) = (connection_id IS NULL))
);
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['github_installations','github_repositories'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY',t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY',t);
        EXECUTE format('CREATE POLICY tenant ON %I USING (workspace_id=zack_current_workspace()) WITH CHECK (workspace_id=zack_current_workspace())',t);
        IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
            EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON %I TO zack_runtime',t);
        END IF;
    END LOOP;
END $$;
-- A repository moves issues through one connector. Where several were switched on, the one that was
-- changed last stays.
UPDATE connectors c SET enabled=false,rev=c.rev+1,updated_at=now()
WHERE c.provider='github' AND c.enabled AND c.archived_at IS NULL AND EXISTS(
    SELECT FROM connectors o WHERE o.workspace_id=c.workspace_id AND o.provider='github' AND o.enabled
      AND o.archived_at IS NULL AND o.config->>'repo_id'=c.config->>'repo_id' AND (o.updated_at,o.id)>(c.updated_at,c.id));
CREATE UNIQUE INDEX github_repository ON connectors(workspace_id,(config->>'repo_id'))
    WHERE provider='github' AND enabled AND archived_at IS NULL;
