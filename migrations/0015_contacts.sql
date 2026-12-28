SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- Who a project talks to, and what was said. The next step of a contact is an ordinary issue, so
-- it needs neither a table nor a reminder of its own.
CREATE TABLE contacts (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,id),
    rev bigint NOT NULL DEFAULT 1 CHECK (rev > 0),
    updated_at timestamptz NOT NULL DEFAULT now(),
    archived_at timestamptz,
    project_id uuid NOT NULL,
    creator_id uuid NOT NULL,
    owner_id uuid,
    next_id uuid,
    scope text NOT NULL DEFAULT 'workspace' CHECK (scope IN ('private','workspace')),
    stage text NOT NULL DEFAULT 'lead' CHECK (stage IN ('lead','talking','offer','won','lost')),
    name text NOT NULL CHECK (btrim(name) <> '' AND length(name) <= 180),
    company text CHECK (length(company) <= 160),
    email text CHECK (length(email) <= 254),
    phone text CHECK (length(phone) <= 60),
    FOREIGN KEY (workspace_id,project_id) REFERENCES projects(workspace_id,id),
    FOREIGN KEY (workspace_id,creator_id) REFERENCES actors(workspace_id,id),
    FOREIGN KEY (workspace_id,owner_id) REFERENCES actors(workspace_id,id),
    FOREIGN KEY (workspace_id,next_id) REFERENCES issues(workspace_id,id)
);
CREATE INDEX contacts_by_project ON contacts(workspace_id,project_id,lower(name),id);
CREATE INDEX contacts_by_next ON contacts(workspace_id,next_id) WHERE next_id IS NOT NULL;

CREATE TABLE contact_notes (
    workspace_id uuid NOT NULL REFERENCES workspaces(id),
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id,id),
    rev bigint NOT NULL DEFAULT 1 CHECK (rev > 0),
    updated_at timestamptz NOT NULL DEFAULT now(),
    archived_at timestamptz,
    contact_id uuid NOT NULL,
    author_id uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('note','meeting')),
    at timestamptz NOT NULL,
    text text NOT NULL CHECK (btrim(text) <> '' AND length(text) <= 20000),
    attendees text[] NOT NULL DEFAULT '{}' CHECK (cardinality(attendees) <= 50),
    FOREIGN KEY (workspace_id,contact_id) REFERENCES contacts(workspace_id,id),
    FOREIGN KEY (workspace_id,author_id) REFERENCES actors(workspace_id,id)
);
CREATE INDEX contact_timeline ON contact_notes(workspace_id,contact_id,at DESC,id DESC);

-- One more kind. Every row already passed the shorter list, so nothing has to be scanned again. The
-- check that is dropped is replaced by the wider one in the same statement.
ALTER TABLE memory_entities
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT memory_entities_kind_check,
    ADD CONSTRAINT memory_entities_kind_check
        CHECK (kind IN ('issue','project','page','fact','actor','comment','contact')) NOT VALID;

DO $$
DECLARE
    t text;
    provision boolean := EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime');
BEGIN
    FOREACH t IN ARRAY ARRAY['contacts','contact_notes'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY',t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY',t);
        EXECUTE format('CREATE POLICY tenant ON %I USING (workspace_id=zack_current_workspace()) WITH CHECK (workspace_id=zack_current_workspace())',t);
        IF provision THEN
            EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON %I TO zack_runtime',t);
        END IF;
    END LOOP;
END $$;

-- The names a contact links to and whether its search document is current. Both tables, and
-- `zack_mentions`, come with 0020 and 0021. A function looks them up when it runs, and nobody writes a
-- contact before all migrations are done. A contact speaks with its own fields and all its notes.
CREATE FUNCTION zack_index_contact() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    tenant uuid;
    contact uuid;
BEGIN
    IF TG_TABLE_NAME='contact_notes' THEN
        IF TG_OP='DELETE' THEN tenant := OLD.workspace_id; contact := OLD.contact_id;
        ELSE tenant := NEW.workspace_id; contact := NEW.contact_id; END IF;
    ELSIF TG_OP='DELETE' THEN
        tenant := OLD.workspace_id; contact := OLD.id;
        DELETE FROM search_sources WHERE workspace_id=tenant AND kind='contact' AND object_id=contact;
    ELSE
        tenant := NEW.workspace_id; contact := NEW.id;
        INSERT INTO search_sources(workspace_id,kind,object_id,rev) VALUES (tenant,'contact',contact,NEW.rev)
        ON CONFLICT (workspace_id,kind,object_id) DO UPDATE SET rev=EXCLUDED.rev;
    END IF;
    DELETE FROM link_mentions WHERE workspace_id=tenant AND kind='contact' AND object_id=contact;
    INSERT INTO link_mentions SELECT DISTINCT tenant,'contact',contact,name FROM (
        SELECT concat_ws(E'\n',k.company,k.email,k.phone) FROM contacts k WHERE k.workspace_id=tenant AND k.id=contact
        UNION ALL SELECT concat_ws(E'\n',n.text,array_to_string(n.attendees,', ')) FROM contact_notes n
            WHERE n.workspace_id=tenant AND n.contact_id=contact AND n.archived_at IS NULL
    ) said(body), zack_mentions(body) name WHERE strpos(body,'[[')>0;
    RETURN NULL;
END $$;
CREATE TRIGGER index_contact AFTER INSERT OR UPDATE OR DELETE ON contacts
    FOR EACH ROW EXECUTE FUNCTION zack_index_contact();
CREATE TRIGGER index_contact AFTER INSERT OR UPDATE OR DELETE ON contact_notes
    FOR EACH ROW EXECUTE FUNCTION zack_index_contact();
