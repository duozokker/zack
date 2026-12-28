SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- Only the new derived tables need exclusive access during the backfill.
-- Existing readers can continue reading the original documents and objects.
-- A document written between migrations was already indexed by its trigger.
ALTER TABLE search_sources NO FORCE ROW LEVEL SECURITY;
LOCK TABLE search_postings IN SHARE MODE;
DO $$ DECLARE tenant uuid; BEGIN
    FOR tenant IN SELECT DISTINCT workspace_id FROM search_sources LOOP
        PERFORM set_config('zack.workspace_id',tenant::text,true);
        INSERT INTO search_postings
            SELECT d.workspace_id,d.id,zack_search_terms(d)
            FROM search_documents d WHERE d.workspace_id=tenant
              AND NOT EXISTS (SELECT FROM search_postings p WHERE p.workspace_id=tenant AND p.document_id=d.id);
        UPDATE search_sources s SET document_rev=d.source_rev
        FROM memory_entities e JOIN search_documents d ON d.workspace_id=e.workspace_id AND d.entity_id=e.id
        WHERE e.workspace_id=tenant AND s.workspace_id=tenant AND s.kind=e.kind
          AND s.object_id=e.object_id AND s.rev=d.source_rev;
    END LOOP;
END $$;
ALTER TABLE search_sources FORCE ROW LEVEL SECURITY;
CREATE INDEX postings_by_term ON search_postings(workspace_id,term,document_id);
