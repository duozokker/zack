SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '1min';

-- The workspace number stays put. A project keeps every prefix it has used,
-- and every issue keeps its place in every numbered project it has visited.
ALTER TABLE projects ADD COLUMN IF NOT EXISTS prefix text;

-- Neither reservation table has foreign keys. Prefixes must outlive deleted
-- projects, and numbers belong even to drafts and issues that no longer exist.
CREATE TABLE IF NOT EXISTS project_prefixes (
    workspace_id uuid NOT NULL,
    prefix text NOT NULL CHECK (prefix COLLATE "C" ~ '^[A-Z][A-Z0-9]{1,9}$' AND prefix <> 'ZCK'),
    project_id uuid NOT NULL,
    PRIMARY KEY (workspace_id,prefix)
);
CREATE INDEX IF NOT EXISTS prefixes_by_project ON project_prefixes(workspace_id,project_id);

CREATE TABLE IF NOT EXISTS issue_keys (
    workspace_id uuid NOT NULL,
    project_id uuid NOT NULL,
    issue_id uuid NOT NULL,
    number bigint NOT NULL CHECK (number BETWEEN 1 AND 4294967295),
    PRIMARY KEY (workspace_id,project_id,issue_id),
    UNIQUE (workspace_id,project_id,number)
);
CREATE INDEX IF NOT EXISTS keys_by_issue ON issue_keys(workspace_id,issue_id);

ALTER TABLE project_prefixes ENABLE ROW LEVEL SECURITY;
ALTER TABLE project_prefixes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant ON project_prefixes;
CREATE POLICY tenant ON project_prefixes USING (workspace_id=zack_current_workspace())
    WITH CHECK (workspace_id=zack_current_workspace());
ALTER TABLE issue_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE issue_keys FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant ON issue_keys;
CREATE POLICY tenant ON issue_keys USING (workspace_id=zack_current_workspace())
    WITH CHECK (workspace_id=zack_current_workspace());

-- The workspace row is locked before a write. Assign missing numbers in
-- workspace order when an existing project first chooses a prefix.
CREATE OR REPLACE FUNCTION zack_number_issues() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    project uuid;
    moved uuid;
BEGIN
    IF TG_TABLE_NAME='projects' THEN
        IF TG_OP='UPDATE' AND OLD.prefix IS NOT DISTINCT FROM NEW.prefix THEN RETURN NULL; END IF;
        IF NEW.prefix IS NULL THEN RETURN NULL; END IF;
        project := NEW.id;
        INSERT INTO project_prefixes VALUES (NEW.workspace_id,NEW.prefix,project)
            ON CONFLICT DO NOTHING;
        IF NOT EXISTS (SELECT FROM project_prefixes WHERE workspace_id=NEW.workspace_id
                       AND prefix=NEW.prefix AND project_id=project) THEN
            RAISE unique_violation USING MESSAGE='This prefix is taken.';
        END IF;
    ELSE
        IF TG_OP='UPDATE' AND OLD.project_id IS NOT DISTINCT FROM NEW.project_id THEN RETURN NULL; END IF;
        project := NEW.project_id;
        moved := NEW.id;
        IF NOT EXISTS (SELECT FROM projects WHERE workspace_id=NEW.workspace_id
                       AND id=project AND prefix IS NOT NULL) THEN RETURN NULL; END IF;
    END IF;
    INSERT INTO issue_keys(workspace_id,project_id,issue_id,number)
        SELECT NEW.workspace_id,project,i.id,row_number() OVER (ORDER BY i.number) +
            (SELECT coalesce(max(number),0) FROM issue_keys
             WHERE workspace_id=NEW.workspace_id AND project_id=project)
        FROM issues i WHERE i.workspace_id=NEW.workspace_id AND i.project_id=project
          AND (moved IS NULL OR i.id=moved) AND NOT i.withdrawn
          AND NOT EXISTS (SELECT FROM issue_keys k WHERE k.workspace_id=NEW.workspace_id
                          AND k.project_id=project AND k.issue_id=i.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER number_project AFTER INSERT OR UPDATE OF prefix ON projects
    FOR EACH ROW EXECUTE FUNCTION zack_number_issues();
CREATE OR REPLACE TRIGGER number_issue AFTER INSERT OR UPDATE OF project_id ON issues
    FOR EACH ROW WHEN (NEW.project_id IS NOT NULL) EXECUTE FUNCTION zack_number_issues();

-- These names identify an issue. The caller still checks its audience.
CREATE OR REPLACE VIEW issue_aliases WITH (security_invoker=true) AS
    SELECT workspace_id,project_id,issue_id,prefix||'-'||number AS key
    FROM issue_keys JOIN project_prefixes USING (workspace_id,project_id);

CREATE OR REPLACE FUNCTION zack_issue_key(i issues) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT coalesce((SELECT p.prefix||'-'||k.number FROM projects p
        JOIN issue_keys k ON k.workspace_id=p.workspace_id AND k.project_id=p.id
        WHERE p.workspace_id=i.workspace_id AND p.id=i.project_id AND k.issue_id=i.id),'Z-'||i.number)
$$;
DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT, INSERT ON project_prefixes, issue_keys TO zack_runtime;
        GRANT SELECT ON issue_aliases TO zack_runtime;
    END IF;
END $$;
