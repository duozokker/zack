SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- A conservative index of names, including unresolved links. The Markdown parser
-- still decides which links exist. A qualified target contributes both names.
CREATE TABLE link_mentions (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    kind text NOT NULL,
    object_id uuid NOT NULL,
    name text NOT NULL,
    PRIMARY KEY (workspace_id,kind,object_id,name)
);
CREATE INDEX mentions_by_name ON link_mentions(workspace_id,name,kind,object_id);

CREATE FUNCTION zack_mentions(body text) RETURNS SETOF text LANGUAGE sql IMMUTABLE AS $$
    SELECT DISTINCT part[1]
    FROM regexp_matches(body, '\[\[([^][|]+)', 'g') AS link,
         regexp_matches(link[1], '([a-z0-9_/-]+)', 'g') AS part
    WHERE length(part[1]) <= 120
$$;

-- Backfill inside the migration transaction as table owner, including private
-- sources. Existing rows may predate the search or graph index.
ALTER TABLE pages NO FORCE ROW LEVEL SECURITY;
ALTER TABLE comments NO FORCE ROW LEVEL SECURITY;
ALTER TABLE issues NO FORCE ROW LEVEL SECURITY;
INSERT INTO link_mentions
    SELECT workspace_id,kind,id,zack_mentions(body) FROM (
        SELECT workspace_id,'page' AS kind,id,markdown AS body FROM pages
        UNION ALL SELECT workspace_id,'comment',id,body FROM comments
        UNION ALL SELECT workspace_id,'issue',id,concat_ws(E'\n',body,stand->>'goal',stand->>'done',
            stand->>'next',stand->>'where',stand->>'open') FROM issues
    ) sources WHERE strpos(body,'[[')>0;
ALTER TABLE pages FORCE ROW LEVEL SECURITY;
ALTER TABLE comments FORCE ROW LEVEL SECURITY;
ALTER TABLE issues FORCE ROW LEVEL SECURITY;
ALTER TABLE link_mentions ENABLE ROW LEVEL SECURITY;
ALTER TABLE link_mentions FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON link_mentions USING (workspace_id=zack_current_workspace())
    WITH CHECK (workspace_id=zack_current_workspace());
DO $$ BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
        GRANT SELECT, INSERT, DELETE ON link_mentions TO zack_runtime;
    END IF;
END $$;

CREATE FUNCTION zack_index_mentions() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    body text;
BEGIN
    IF TG_OP <> 'INSERT' THEN
        DELETE FROM link_mentions WHERE workspace_id=OLD.workspace_id AND kind=TG_ARGV[0] AND object_id=OLD.id;
    END IF;
    IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
    IF TG_ARGV[0]='page' THEN body := NEW.markdown;
    ELSIF TG_ARGV[0]='comment' THEN body := NEW.body;
    ELSE body := concat_ws(E'\n',NEW.body,NEW.stand->>'goal',NEW.stand->>'done',
        NEW.stand->>'next',NEW.stand->>'where',NEW.stand->>'open');
    END IF;
    IF strpos(body,'[[')>0 THEN
        INSERT INTO link_mentions SELECT NEW.workspace_id,TG_ARGV[0],NEW.id,zack_mentions(body);
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER index_mentions AFTER INSERT OR UPDATE OF markdown OR DELETE ON pages
    FOR EACH ROW EXECUTE FUNCTION zack_index_mentions('page');
CREATE TRIGGER index_mentions AFTER INSERT OR UPDATE OF body OR DELETE ON comments
    FOR EACH ROW EXECUTE FUNCTION zack_index_mentions('comment');
CREATE TRIGGER index_mentions AFTER INSERT OR UPDATE OF body,stand OR DELETE ON issues
    FOR EACH ROW EXECUTE FUNCTION zack_index_mentions('issue');

CREATE INDEX private_issues ON issues(workspace_id,creator_id,id) WHERE scope='private';
CREATE INDEX private_pages ON pages(workspace_id,owner_id,id) WHERE scope='private';
CREATE INDEX private_facts ON memory_facts(workspace_id,owner_id,id) WHERE scope='private';
CREATE INDEX facts_by_source ON memory_facts(workspace_id,source_ref);
CREATE INDEX edges_by_source ON memory_edges(workspace_id,source_ref);
CREATE INDEX entities_by_object ON memory_entities(workspace_id,object_id);
