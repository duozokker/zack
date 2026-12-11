ALTER TYPE "public"."event_entity" ADD VALUE 'request_secret' BEFORE 'task';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'request' BEFORE 'task';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'request' BEFORE 'assigned';--> statement-breakpoint
CREATE TABLE "request" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"requester_id" uuid NOT NULL,
	"owner_id" uuid NOT NULL,
	"task_id" uuid,
	"question" jsonb NOT NULL,
	"deadline" timestamp with time zone NOT NULL,
	"prompt" jsonb,
	"prompt_key" text,
	"approval" jsonb,
	"run_id" uuid,
	"action" jsonb,
	"clarify" jsonb,
	"selections" text[],
	"verdict" text,
	"consumed_at" timestamp with time zone,
	"closed_at" timestamp with time zone,
	"risky_fallback" boolean DEFAULT false NOT NULL,
	"reminded_at" timestamp with time zone,
	"handoff" jsonb,
	"target_id" uuid,
	"reviewer_id" uuid,
	"routed_at" timestamp with time zone,
	"stopped_at" timestamp with time zone,
	"decision" text,
	"autonomy" text,
	"decided_at" timestamp with time zone,
	"evidence" text,
	"secret_ref" uuid,
	"fallback_at" timestamp with time zone,
	"answer" text,
	"answered_at" timestamp with time zone,
	"acknowledged" text
);
--> statement-breakpoint
CREATE TABLE "request_secret" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"request_id" uuid NOT NULL,
	"recipient_id" uuid NOT NULL,
	"sealed" text,
	"expires_at" timestamp with time zone NOT NULL,
	"fetched_at" timestamp with time zone,
	"expired_at" timestamp with time zone
);
--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "autonomy_preset" text;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "action_policy" jsonb;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "capability_profile" jsonb;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "request_id" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "stand" jsonb;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "clarifications" jsonb;--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_requester_id_actor_id_fk" FOREIGN KEY ("requester_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_owner_id_actor_id_fk" FOREIGN KEY ("owner_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_run_id_agent_run_id_fk" FOREIGN KEY ("run_id") REFERENCES "public"."agent_run"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_target_id_actor_id_fk" FOREIGN KEY ("target_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request" ADD CONSTRAINT "request_reviewer_id_actor_id_fk" FOREIGN KEY ("reviewer_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request_secret" ADD CONSTRAINT "request_secret_request_id_request_id_fk" FOREIGN KEY ("request_id") REFERENCES "public"."request"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "request_secret" ADD CONSTRAINT "request_secret_recipient_id_actor_id_fk" FOREIGN KEY ("recipient_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "request_requester_id_created_at_index" ON "request" USING btree ("requester_id","created_at");--> statement-breakpoint
CREATE UNIQUE INDEX "request_requester_id_prompt_key_index" ON "request" USING btree ("requester_id","prompt_key");--> statement-breakpoint
CREATE INDEX "request_owner_id_created_at_index" ON "request" USING btree ("owner_id","created_at");--> statement-breakpoint
CREATE INDEX "request_target_id_answered_at_index" ON "request" USING btree ("target_id","answered_at");--> statement-breakpoint
CREATE INDEX "request_task_id_index" ON "request" USING btree ("task_id");--> statement-breakpoint
CREATE INDEX "request_deadline_index" ON "request" USING btree ("deadline") WHERE "request"."fallback_at" is null and "request"."answered_at" is null;--> statement-breakpoint
CREATE INDEX "request_secret_expires_at_index" ON "request_secret" USING btree ("expires_at") WHERE "request_secret"."sealed" is not null;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_request_id_request_id_fk" FOREIGN KEY ("request_id") REFERENCES "public"."request"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_request_id_unique" UNIQUE("request_id");