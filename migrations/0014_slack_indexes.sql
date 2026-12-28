SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

CREATE INDEX slack_pending_item
    ON notification_outbox(workspace_id,connector_id,recipient,item,commit_seq,id)
    WHERE status IN ('pending','claimed');
CREATE INDEX requests_by_issue ON requests(workspace_id,issue_id);
