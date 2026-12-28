-- The three NOT EXISTS checks need hashable item keys for the whole backlog.
-- Parsing each outer id here can make PostgreSQL rescan all requests per card.
DELETE FROM notification_outbox WHERE workspace_id=$1 AND id IN (
       SELECT o.id FROM notification_outbox o JOIN audit_events e ON e.workspace_id=o.workspace_id AND e.id=o.event_id
       WHERE o.workspace_id=$1 AND o.available_at<now()-interval '30 days'
         AND o.status IN ('skipped','canceled','sent') AND (NOT o.uncertain OR o.slack_redacted)
         AND (o.status<>'sent' OR ((o.slack_redacted OR o.template_args->>'event'='edit'
              OR (o.item LIKE 'request:%' AND NOT EXISTS(SELECT FROM requests r WHERE r.workspace_id=$1
                AND o.item='request:'||r.id::text AND r.issue_id IS NOT NULL)))
          AND (NOT e.undoable OR o.template_args->>'event'='edit')
          AND NOT EXISTS(SELECT FROM notification_outbox p WHERE p.workspace_id=$1 AND p.item=o.item AND p.status IN ('pending','claimed'))
          AND NOT EXISTS(SELECT FROM requests r WHERE r.workspace_id=$1 AND o.item='request:'||r.id::text
             AND r.state IN ('pending','fallback','pending_release','released','open'))
          AND NOT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND o.item='issue:'||i.id::text
             AND i.status NOT IN ('done','canceled'))))
       ORDER BY o.available_at LIMIT 1000)
