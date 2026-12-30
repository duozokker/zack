SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '1min';

-- The digest stays the same after a redaction so a retry cannot put the text back.
CREATE TABLE IF NOT EXISTS saved_chats (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    owner_id uuid NOT NULL,
    actor_id uuid NOT NULL,
    app text NOT NULL,
    session text NOT NULL,
    part integer NOT NULL CHECK (part > 0),
    digest bytea NOT NULL,
    title text NOT NULL,
    folder text,
    started_at timestamptz,
    ended_at timestamptz,
    note text,
    transcript text NOT NULL,
    urgent boolean NOT NULL DEFAULT false,
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting','filed','skipped','failed')),
    result text,
    page_ids uuid[] NOT NULL DEFAULT '{}',
    rev bigint NOT NULL DEFAULT 1 CHECK (rev > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,id),
    FOREIGN KEY (workspace_id,owner_id) REFERENCES actors(workspace_id,id),
    FOREIGN KEY (workspace_id,actor_id) REFERENCES actors(workspace_id,id),
    UNIQUE (workspace_id,owner_id,session,part,digest),
    CHECK (started_at <= ended_at)
);
CREATE INDEX IF NOT EXISTS saved_newest ON saved_chats(workspace_id,owner_id,created_at DESC,id DESC);

-- No text survives here, including the original session name.
CREATE TABLE IF NOT EXISTS deleted_saved_sessions (
    workspace_id uuid NOT NULL,
    owner_id uuid NOT NULL,
    session_hash bytea NOT NULL,
    PRIMARY KEY (workspace_id,owner_id,session_hash),
    FOREIGN KEY (workspace_id,owner_id) REFERENCES actors(workspace_id,id)
);

-- A fact may be shared. Only its author sees where the words came from.
CREATE TABLE IF NOT EXISTS saved_citations (
    workspace_id uuid NOT NULL,
    fact_id uuid NOT NULL,
    chat_id uuid NOT NULL,
    location text,
    PRIMARY KEY (workspace_id,fact_id),
    FOREIGN KEY (workspace_id,fact_id) REFERENCES memory_facts(workspace_id,id) ON DELETE CASCADE,
    FOREIGN KEY (workspace_id,chat_id) REFERENCES saved_chats(workspace_id,id) ON DELETE CASCADE
);
ALTER TABLE saved_citations ENABLE ROW LEVEL SECURITY;
ALTER TABLE saved_citations FORCE ROW LEVEL SECURITY;

-- The same agent can have two installations with different grants. The operation
-- sets its connection for this transaction only. Nothing else sees these rows.
ALTER TABLE saved_chats ENABLE ROW LEVEL SECURITY;
ALTER TABLE saved_chats FORCE ROW LEVEL SECURITY;
ALTER TABLE deleted_saved_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE deleted_saved_sessions FORCE ROW LEVEL SECURITY;
CREATE OR REPLACE FUNCTION zack_saved_reader(ws uuid, person uuid) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT
    ws=zack_current_workspace() AND EXISTS (
        SELECT FROM connections c JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
        JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=person
        WHERE c.workspace_id=ws AND c.actor_id=zack_current_actor()
          AND c.id=nullif(current_setting('zack.saved_connection',true),'')::uuid
          AND c.revoked_at IS NULL AND c.archived_at IS NULL
          AND a.enabled AND a.archived_at IS NULL
          AND o.kind='human' AND o.enabled AND o.archived_at IS NULL
          AND (a.id=o.id OR (a.kind='agent' AND a.owner_id=o.id AND 'private'=ANY(c.scopes))))
$$;
DO $$ BEGIN
    CREATE POLICY citation ON saved_citations USING (EXISTS (
        SELECT FROM saved_chats c WHERE c.workspace_id=saved_citations.workspace_id AND c.id=chat_id
    ));
    CREATE POLICY reader ON saved_chats USING (zack_saved_reader(workspace_id,owner_id));
    CREATE POLICY owner_delete ON saved_chats AS RESTRICTIVE FOR DELETE
        USING (owner_id=zack_current_actor());
    CREATE POLICY reader ON deleted_saved_sessions FOR SELECT
        USING (zack_saved_reader(workspace_id,owner_id));
    CREATE POLICY owner_insert ON deleted_saved_sessions FOR INSERT
        WITH CHECK (owner_id=zack_current_actor() AND zack_saved_reader(workspace_id,owner_id));

EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT, INSERT ON saved_citations, deleted_saved_sessions TO zack_runtime;
        GRANT SELECT, INSERT, DELETE, UPDATE (transcript,note,title,folder,state,result,page_ids,rev,updated_at) ON saved_chats TO zack_runtime;
    END IF;
END $$;
