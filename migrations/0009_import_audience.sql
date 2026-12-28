-- The v1 import gave every old version and name of a page the audience the page had on that day.
-- 0008 could not judge them, because the import ran after it. v1 let pages begin as drafts, and
-- nothing in the imported rows proves which of the old ones were ever published.
--
-- So this does not guess. Of what the import wrote, others keep only what the page says in public
-- today: a version with its current name, title and text, and its current name. Of a page that is
-- private today they keep nothing. Everything else goes back to the owner of the page, who still
-- reads all of it. Nothing somebody wrote is deleted, and nothing releases these rows later.
--
-- Facts stay as they are. v1 showed the accepted facts of a page to everybody who could open the
-- page, and in v2 too a fact is only read together with its page.
--
-- What was written in v2 stays as it is, a workspace without an import is left alone, and a second
-- run changes nothing.

-- The locks below stop all work on pages. Rather fail and leave the running server alone than queue
-- in front of it: a migration that fails changes nothing and can be started again.
SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';
DO $$ DECLARE t text; BEGIN
    FOREACH t IN ARRAY ARRAY['workspaces','actors','pages','page_versions','page_aliases','issues','comments',
                             'memory_entities','memory_edges','migration_map'] LOOP
        EXECUTE format('ALTER TABLE %I NO FORCE ROW LEVEL SECURITY',t);
    END LOOP;
END $$;

-- Every imported page with the revision the import ended at. That is its first version that is not
-- an old one of v1. Pages that are private today count too: sharing one must not publish its past.
CREATE TEMP TABLE imported_0009 ON COMMIT DROP AS
    SELECT p.workspace_id,p.id,p.slug,p.owner_id,p.scope='workspace' AS shared,p.title,p.markdown,
        (SELECT min(v.rev) FROM page_versions v WHERE v.workspace_id=p.workspace_id AND v.page_id=p.id
            AND NOT EXISTS (SELECT FROM migration_map o WHERE o.workspace_id=v.workspace_id
                AND o.source_table='doc_version' AND o.source_id=v.id::text)) AS rev
    FROM pages p JOIN migration_map m ON m.workspace_id=p.workspace_id AND m.source_table='doc#current' AND m.source_id=p.id::text;

CREATE TEMP TABLE versions_0009 ON COMMIT DROP AS
    SELECT v.workspace_id,v.id FROM imported_0009 i
    JOIN page_versions v ON v.workspace_id=i.workspace_id AND v.page_id=i.id AND v.rev<=i.rev
    WHERE v.scope='workspace' AND NOT (i.shared AND v.slug=i.slug AND v.title=i.title AND v.markdown=i.markdown);

-- A name somebody shared the page under in v2 is shared on purpose.
CREATE TEMP TABLE names_0009 ON COMMIT DROP AS
    SELECT a.workspace_id,a.id,a.page_id,a.slug,i.owner_id FROM imported_0009 i
    JOIN page_aliases a ON a.workspace_id=i.workspace_id AND a.page_id=i.id
    WHERE a.scope='workspace' AND NOT (i.shared AND a.slug=i.slug) AND NOT EXISTS (SELECT FROM page_versions v WHERE v.workspace_id=a.workspace_id
        AND v.page_id=a.page_id AND v.slug=a.slug AND v.scope='workspace' AND v.rev>i.rev);

-- Each row already carries the owner its page had, and pages do not change hands.
UPDATE page_versions v SET scope='private',audience_verified=false FROM versions_0009 h
    WHERE v.workspace_id=h.workspace_id AND v.id=h.id;
-- An owner has a private name once, as in 0008. What is deleted here is only the second index row of the
-- same name, nothing somebody wrote.
DELETE FROM page_aliases a USING names_0009 h WHERE a.workspace_id=h.workspace_id AND a.id=h.id
    AND EXISTS (SELECT FROM page_aliases o WHERE o.workspace_id=a.workspace_id AND o.slug=a.slug
        AND o.scope='private' AND o.owner_id=a.owner_id);
UPDATE page_aliases a SET scope='private',audience_verified=false FROM names_0009 h
    WHERE a.workspace_id=h.workspace_id AND a.id=h.id;

-- Text links that reach a page only by a name that was just withdrawn, as in 0008.
CREATE TEMP TABLE unproven_0009 ON COMMIT DROP AS
    SELECT DISTINCT e.workspace_id,e.id,h.owner_id FROM memory_edges e
    JOIN memory_entities b ON b.workspace_id=e.workspace_id AND b.id=e.to_id AND b.kind='page'
    JOIN names_0009 h ON h.workspace_id=e.workspace_id AND h.page_id=b.object_id
    JOIN memory_entities n ON n.workspace_id=e.workspace_id AND n.id=e.from_id
    CROSS JOIN LATERAL (
        SELECT s.markdown AS body FROM pages s WHERE n.kind='page' AND s.workspace_id=n.workspace_id AND s.id=n.object_id
        UNION ALL
        SELECT concat_ws(' ',x.body,x.stand::text) FROM issues x WHERE n.kind='issue' AND x.workspace_id=n.workspace_id AND x.id=n.object_id
        UNION ALL
        SELECT c.body FROM comments c WHERE n.kind='comment' AND c.workspace_id=n.workspace_id AND c.id=n.object_id
    ) t
    WHERE e.scope='workspace' AND e.predicate='wikilink'
    AND NOT EXISTS (SELECT FROM page_aliases a CROSS JOIN unnest(ARRAY['[[',':']) l CROSS JOIN unnest(ARRAY[']]','|','\|']) r
        WHERE a.workspace_id=h.workspace_id AND a.page_id=h.page_id AND a.scope='workspace' AND strpos(t.body,l||a.slug||r)>0);
DELETE FROM memory_edges e USING unproven_0009 u WHERE u.workspace_id=e.workspace_id AND u.id=e.id
    AND EXISTS (SELECT FROM memory_edges o WHERE o.workspace_id=e.workspace_id AND o.from_id=e.from_id AND o.to_id=e.to_id
        AND o.predicate=e.predicate AND o.source_ref=e.source_ref AND o.owner_id=u.owner_id);
UPDATE memory_edges e SET scope='private',owner_id=u.owner_id,audience_verified=false FROM unproven_0009 u
    WHERE u.workspace_id=e.workspace_id AND u.id=e.id;

-- Replicas and cursors made before this still hold what was withdrawn.
UPDATE workspaces w SET access_epoch=access_epoch+1 WHERE w.id IN (
    SELECT workspace_id FROM versions_0009 UNION SELECT workspace_id FROM names_0009);
SET CONSTRAINTS ALL IMMEDIATE;

DO $$ DECLARE t text; BEGIN
    FOREACH t IN ARRAY ARRAY['workspaces','actors','pages','page_versions','page_aliases','issues','comments',
                             'memory_entities','memory_edges','migration_map'] LOOP
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY',t);
    END LOOP;
END $$;
