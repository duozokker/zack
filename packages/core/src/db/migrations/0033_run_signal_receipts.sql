CREATE TABLE "run_signal_receipt" (
	"run_id" uuid NOT NULL,
	"cursor" bigint NOT NULL,
	CONSTRAINT "run_signal_receipt_run_id_cursor_pk" PRIMARY KEY("run_id","cursor")
);
--> statement-breakpoint
ALTER TABLE "agent_signal" ADD COLUMN "outcome_text" text;--> statement-breakpoint
ALTER TABLE "run_signal_receipt" ADD CONSTRAINT "run_signal_receipt_run_id_agent_run_id_fk" FOREIGN KEY ("run_id") REFERENCES "public"."agent_run"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "run_signal_receipt" ADD CONSTRAINT "run_signal_receipt_cursor_agent_signal_cursor_fk" FOREIGN KEY ("cursor") REFERENCES "public"."agent_signal"("cursor") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "agent_signal_agent_id_task_id_cursor_index" ON "agent_signal" USING btree ("agent_id","task_id","cursor");
--> statement-breakpoint
-- A legacy launch acknowledged one outcome. Preserve the earliest when
-- its cursor is known and leave later settlements pending if ambiguous.
-- Choose before applying the old watermark so we do not acknowledge a
-- later outcome when the first is already covered by listen_after.
INSERT INTO run_signal_receipt (run_id, cursor)
SELECT run.id, first_outcome.cursor
FROM agent_run AS run
JOIN request ON request.run_id = run.id
JOIN LATERAL (
  SELECT signal.cursor
  FROM agent_signal AS signal
  WHERE signal.request_id = request.id
    AND signal.agent_id = run.agent_id
    AND signal.task_id = run.task_id
    AND signal.kind = 'outcome'
  ORDER BY signal.cursor
  LIMIT 1
) AS first_outcome ON true
WHERE run.ended_at IS NULL
  AND request.woke_at IS NOT NULL
  AND first_outcome.cursor > run.listen_after;
--> statement-breakpoint
-- Older focused outcomes reserved the answer text without the signal cursor.
-- Attach the reservation to its outcome so claiming the wake records a receipt.
WITH reserved AS (
  SELECT run.id, candidate.cursor
  FROM agent_run AS run
  JOIN LATERAL (
    SELECT signal.cursor
    FROM agent_signal AS signal
    JOIN request ON request.id = signal.request_id
    WHERE signal.agent_id = run.agent_id
      AND signal.task_id = run.task_id
      AND signal.kind = 'outcome'
      AND signal.cursor > run.listen_after
      AND request.run_id = run.id
      AND request.woke_at IS NULL
      AND (
        (request.id = run.waiting_request_id
          AND run.resume_answer LIKE 'Zack request ' || request.id || ':%')
        OR (run.resume_answer LIKE 'Zack key request '
          || (request.approval->'review'->>'batch') || ' (outcome is task data).%')
      )
    -- A late answer may follow a fallback for the same request. Match the
    -- reserved outcome's status before choosing a cursor.
    ORDER BY (
      (run.resume_answer LIKE 'Zack request %: failed.%') <>
      (split_part(signal.message, ' · ', 1) IN ('sweep', 'request.wait', 'request.ack'))
    ), signal.cursor
    LIMIT 1
  ) AS candidate ON true
  WHERE run.ended_at IS NULL
    AND (run.state = 'needs_input' OR run.launched_at IS NULL)
    AND run.resume_signal_cursor IS NULL
)
UPDATE agent_run AS run
SET resume_signal_cursor = reserved.cursor
FROM reserved
WHERE run.id = reserved.id;
