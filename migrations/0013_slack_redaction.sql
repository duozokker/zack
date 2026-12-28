SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- A receipt may outlive the installation and the delivery pilot. Remember
-- successful privacy edits so a restart only queues outstanding work.
ALTER TABLE notification_outbox ADD COLUMN slack_redacted boolean NOT NULL DEFAULT false;
-- A private/public/private sequence could have queued more than one edit
-- on the previous schema. Preserve any active lease ahead of pending work.
ALTER TABLE notification_outbox NO FORCE ROW LEVEL SECURITY;
WITH ranked AS (
    SELECT workspace_id,id,row_number() OVER (
      PARTITION BY workspace_id,connector_id,template_args->>'redact'
      ORDER BY (status='claimed') DESC,claim_until DESC NULLS LAST,commit_seq DESC,id
    ) AS position
    FROM notification_outbox
    WHERE status IN ('pending','claimed') AND template_args->>'redact' IS NOT NULL
)
UPDATE notification_outbox o SET status='canceled',reason='superseded',lease=NULL,claim_until=NULL
FROM ranked r WHERE o.workspace_id=r.workspace_id AND o.id=r.id AND r.position>1;
ALTER TABLE notification_outbox FORCE ROW LEVEL SECURITY;
CREATE UNIQUE INDEX slack_redaction_pending
    ON notification_outbox(workspace_id,connector_id,(template_args->>'redact'))
    WHERE status IN ('pending','claimed') AND template_args ? 'redact';
