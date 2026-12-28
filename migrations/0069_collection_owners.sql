SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '1min';

-- A collection of keys belongs to a person. The ones that agents made go to the person the agent
-- works for, and the agent stays a writer, which it was as their owner. Without an active person
-- a collection stays as it is, and only an owner of the workspace can take it over.
ALTER TABLE key_collections NO FORCE ROW LEVEL SECURITY;
ALTER TABLE actors NO FORCE ROW LEVEL SECURITY;
UPDATE key_collections c
SET owner_id=person.id,
    writers=CASE WHEN agent.id=ANY(c.writers) THEN c.writers ELSE c.writers||agent.id END,
    rev=c.rev+1,updated_at=now()
FROM actors agent
JOIN actors person ON person.workspace_id=agent.workspace_id AND person.id=agent.owner_id
WHERE agent.workspace_id=c.workspace_id AND agent.id=c.owner_id AND agent.kind='agent'
  AND person.kind='human' AND person.enabled AND person.archived_at IS NULL;
ALTER TABLE actors FORCE ROW LEVEL SECURITY;
ALTER TABLE key_collections FORCE ROW LEVEL SECURITY;
