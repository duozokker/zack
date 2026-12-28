SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- When an issue was handed in for review. What was in review before this release has no such moment
-- and gets no card, so nobody's inbox fills up with old work. The next move into review sets it.
ALTER TABLE issues ADD COLUMN review_at timestamptz;
CREATE INDEX issues_handed_in ON issues(workspace_id) WHERE review_at IS NOT NULL AND archived_at IS NULL;
-- The card names who moved the issue. Keep that lookup proportional to the moves of one issue, even
-- under forced RLS.
CREATE INDEX audit_issue_moves ON audit_events(workspace_id,(subjects[1]),sync_seq DESC)
    WHERE safe_changes @> '[{"field":"status"}]'::jsonb;
