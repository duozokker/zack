-- Its foreign keys lock workspaces and actors for a moment, see 0009.
SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- What a v1 workspace held and v2 has no place for, as it was. The import writes it once and nobody
-- changes it. Sessions, tokens and stored keys never get here.
--
-- A record without a person is for the owners of the workspace. One that was private in v1, or
-- belongs to a page or request of one person, is for that person alone, not for other owners.
-- Agents read none of it.
--
-- `private_to` is what was right on the day of the import. Something can turn private in v2 later. So
-- whoever builds a way to read this also asks `zack_memory::scope::standing` about the subject and
-- everything the record names, at the moment of reading.
CREATE TABLE legacy_records (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    id uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,id),
    source_table text NOT NULL,
    source_id text NOT NULL,
    at timestamptz,
    -- Who did it in v1. Not a foreign key: v1 kept records of people it had already deleted.
    actor_id uuid,
    private_to uuid,
    FOREIGN KEY (workspace_id,private_to) REFERENCES actors(workspace_id,id),
    subject text,
    data jsonb NOT NULL CHECK (jsonb_typeof(data)='object'),
    UNIQUE NULLS NOT DISTINCT (workspace_id,source_table,source_id,private_to)
);
CREATE INDEX legacy_subject ON legacy_records(workspace_id,subject);

ALTER TABLE legacy_records ENABLE ROW LEVEL SECURITY;
ALTER TABLE legacy_records FORCE ROW LEVEL SECURITY;
CREATE POLICY reader ON legacy_records FOR SELECT USING (
    workspace_id=zack_current_workspace() AND EXISTS (
        SELECT FROM actors a WHERE a.workspace_id=legacy_records.workspace_id AND a.id=zack_current_actor()
        AND a.kind='human' AND a.enabled AND a.archived_at IS NULL
        AND CASE WHEN private_to IS NULL THEN a.role='owner' ELSE a.id=private_to END));
CREATE POLICY import ON legacy_records FOR INSERT WITH CHECK (workspace_id=zack_current_workspace());

-- Only the import, which signs in as the owner of the tables, writes here.
DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT ON legacy_records TO zack_runtime;
    END IF;
END $$;
