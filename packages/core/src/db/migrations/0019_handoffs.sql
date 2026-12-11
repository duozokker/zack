CREATE TABLE "agent_signal" (
	"cursor" bigserial PRIMARY KEY NOT NULL,
	"agent_id" uuid NOT NULL,
	"task_id" uuid,
	"request_id" uuid,
	"kind" text NOT NULL,
	"message" text NOT NULL
);
--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "listen_after" bigint;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "waiting_request_id" uuid;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "first_launched_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "request" ADD COLUMN "handoff_key" text;--> statement-breakpoint
ALTER TABLE "request" ADD COLUMN "woke_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "request" ADD COLUMN "recovery_run_id" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "assigned_by" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "assignment_taken_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "previous_run" jsonb;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "multiple" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "selections" text[];--> statement-breakpoint
ALTER TABLE "agent_signal" ADD CONSTRAINT "agent_signal_agent_id_actor_id_fk" FOREIGN KEY ("agent_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "agent_signal" ADD CONSTRAINT "agent_signal_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "agent_signal" ADD CONSTRAINT "agent_signal_request_id_request_id_fk" FOREIGN KEY ("request_id") REFERENCES "public"."request"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "agent_signal_agent_id_cursor_index" ON "agent_signal" USING btree ("agent_id","cursor");--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_recovery_run_id_agent_run_id_fk" FOREIGN KEY ("recovery_run_id") REFERENCES "public"."agent_run"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_assigned_by_actor_id_fk" FOREIGN KEY ("assigned_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE UNIQUE INDEX "request_requester_id_handoff_key_index" ON "request" USING btree ("requester_id","handoff_key");
--> statement-breakpoint
UPDATE agent_run SET first_launched_at=launched_at WHERE launched_at IS NOT NULL;
--> statement-breakpoint
UPDATE task t
SET assigned_by = coalesce((
  SELECT e.actor_id FROM event e
  CROSS JOIN LATERAL jsonb_array_elements(e.changes) WITH ORDINALITY AS c(change, position)
  WHERE c.change->>'entity'='task' AND c.change->>'id'=t.id::text
    AND c.change->'after'->>'assigneeId'=t.assignee_id::text
    AND c.change->'before'->>'assigneeId' IS DISTINCT FROM t.assignee_id::text
  ORDER BY e.created_at DESC, e.at DESC, e.id DESC, c.position DESC LIMIT 1
), t.creator_id),
assignment_taken_at = CASE WHEN t.stand->>'by'=t.assignee_id::text AND t.stand->>'current'='true'
  THEN (t.stand->>'at')::timestamptz END
WHERE t.assignee_id IS NOT NULL;
--> statement-breakpoint
INSERT INTO agent_signal (agent_id,task_id,kind,message)
SELECT a.id,t.id,'assignment','Assigned · read task.get and the Stand'
FROM task t JOIN actor a ON a.id=t.assignee_id
WHERE a.kind='agent' AND t.status IN ('todo','doing','review','backlog');
--> statement-breakpoint
INSERT INTO agent_signal (agent_id,task_id,request_id,kind,message)
SELECT requester_id,task_id,id,'outcome','Request updated · read request.wait'
FROM request
WHERE (answered_at IS NOT NULL AND acknowledged IS DISTINCT FROM 'answered')
   OR (answered_at IS NULL AND fallback_at IS NOT NULL AND acknowledged IS DISTINCT FROM 'fallback');
--> statement-breakpoint
INSERT INTO agent_signal (agent_id,task_id,request_id,kind,message)
SELECT target_id,task_id,id,'handoff','Handoff released · read request.list'
FROM request
WHERE target_id IS NOT NULL AND answered_at IS NULL AND deadline > now()
AND decision IN ('once','standing','preset');
