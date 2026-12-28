SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- PostgreSQL cannot push @@ or pg_trgm operators below row security. Index
-- equality on candidate keys instead. Exact matching and ranking stay on the
-- original documents and always run after the usual permission checks.
CREATE TABLE search_postings (
    workspace_id uuid NOT NULL,
    document_id uuid NOT NULL,
    term text COLLATE "C" NOT NULL
);
CREATE FUNCTION zack_search_terms(d search_documents) RETURNS SETOF text
LANGUAGE sql STABLE AS $$
    SELECT 'w' || word FROM unnest(tsvector_to_array(d.ts_multi)) word
    UNION SELECT 'w' || word FROM unnest(tsvector_to_array(d.search)) word
    UNION SELECT 't' || gram FROM unnest(show_trgm(lower(d.title)||' '||d.normalized_text)) gram
$$;

-- An object can be written before its document or without one at all.
-- Keep unindexed revisions in the candidate set until their document arrives.
CREATE TABLE search_sources (
    workspace_id uuid NOT NULL,
    kind text NOT NULL,
    object_id uuid NOT NULL,
    rev bigint NOT NULL,
    document_rev bigint,
    PRIMARY KEY (workspace_id,kind,object_id)
);
CREATE INDEX search_pending ON search_sources(workspace_id,object_id) WHERE rev IS DISTINCT FROM document_rev;
DO $$ DECLARE t text; BEGIN
    FOREACH t IN ARRAY ARRAY['actors','projects','pages','issues','comments','memory_facts'] LOOP
        EXECUTE format('ALTER TABLE %I NO FORCE ROW LEVEL SECURITY',t);
    END LOOP;
END $$;
-- Only collect source metadata while changing the source tables. The large
-- posting build runs in a separate transaction, after releasing these locks.
INSERT INTO search_sources(workspace_id,kind,object_id,rev)
    SELECT workspace_id,'actor',id,rev FROM actors
    UNION ALL SELECT workspace_id,'project',id,rev FROM projects
    UNION ALL SELECT workspace_id,'issue',id,rev FROM issues
    UNION ALL SELECT workspace_id,'comment',id,rev FROM comments
    UNION ALL SELECT workspace_id,'page',id,rev FROM pages
    UNION ALL SELECT workspace_id,'fact',id,rev FROM memory_facts;
CREATE INDEX postings_by_document ON search_postings(workspace_id,document_id);
DO $$ DECLARE t text; BEGIN
    FOREACH t IN ARRAY ARRAY['actors','projects','pages','issues','comments','memory_facts'] LOOP
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY',t);
    END LOOP;
    FOREACH t IN ARRAY ARRAY['search_sources','search_postings'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY',t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY',t);
        EXECUTE format('CREATE POLICY tenant ON %I USING (workspace_id=zack_current_workspace()) WITH CHECK (workspace_id=zack_current_workspace())',t);
        IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
            EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON %I TO zack_runtime',t);
        END IF;
    END LOOP;
END $$;

CREATE FUNCTION zack_search_source() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='DELETE' THEN
        DELETE FROM search_sources WHERE workspace_id=OLD.workspace_id AND kind=TG_ARGV[0] AND object_id=OLD.id;
        RETURN OLD;
    END IF;
    INSERT INTO search_sources(workspace_id,kind,object_id,rev)
    VALUES (NEW.workspace_id,TG_ARGV[0],NEW.id,NEW.rev)
    ON CONFLICT (workspace_id,kind,object_id) DO UPDATE SET rev=EXCLUDED.rev;
    RETURN NEW;
END $$;
DO $$ DECLARE source record; BEGIN
    FOR source IN SELECT * FROM (VALUES ('actors','actor'),('projects','project'),('issues','issue'),
        ('comments','comment'),('pages','page'),('memory_facts','fact')) AS sources(t,k) LOOP
        EXECUTE format('CREATE TRIGGER mark_search_source AFTER INSERT OR UPDATE OF rev OR DELETE ON %I
            FOR EACH ROW EXECUTE FUNCTION zack_search_source(%L)',source.t,source.k);
    END LOOP;
END $$;

CREATE FUNCTION zack_search_document() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        IF TG_OP='DELETE' OR OLD.id<>NEW.id OR OLD.title<>NEW.title OR OLD.normalized_text<>NEW.normalized_text THEN
            DELETE FROM search_postings WHERE workspace_id=OLD.workspace_id AND document_id=OLD.id;
        END IF;
        IF TG_OP='DELETE' OR OLD.entity_id<>NEW.entity_id THEN
            UPDATE search_sources s SET document_rev=NULL FROM memory_entities e
            WHERE e.workspace_id=OLD.workspace_id AND e.id=OLD.entity_id
              AND s.workspace_id=e.workspace_id AND s.kind=e.kind AND s.object_id=e.object_id;
        END IF;
    END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    IF TG_OP='INSERT' OR OLD.id<>NEW.id OR OLD.title<>NEW.title OR OLD.normalized_text<>NEW.normalized_text THEN
        INSERT INTO search_postings SELECT NEW.workspace_id,NEW.id,zack_search_terms(NEW);
    END IF;
    UPDATE search_sources s SET document_rev=NEW.source_rev FROM memory_entities e
    WHERE e.workspace_id=NEW.workspace_id AND e.id=NEW.entity_id
      AND s.workspace_id=e.workspace_id AND s.kind=e.kind AND s.object_id=e.object_id;
    RETURN NEW;
END $$;
CREATE TRIGGER update_search_candidates AFTER INSERT OR UPDATE OF id,title,normalized_text,entity_id,source_rev OR DELETE
    ON search_documents FOR EACH ROW EXECUTE FUNCTION zack_search_document();
