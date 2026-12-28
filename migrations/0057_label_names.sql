SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- An archived label gives its name back. Bringing it back needs the name to be free again.
CREATE UNIQUE INDEX labels_live_name ON labels(workspace_id,name) WHERE archived_at IS NULL;
-- The index above keeps the names of all labels apart that anybody can pick.
-- squawk-ignore ban-drop-constraint
ALTER TABLE labels DROP CONSTRAINT labels_workspace_id_name_key;
