CREATE TYPE "public"."run_executor" AS ENUM('t3', 'claude', 'codex');--> statement-breakpoint
CREATE TYPE "public"."run_state" AS ENUM('running', 'succeeded', 'blocked', 'needs_input', 'cancelled', 'lost');--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'agent_run';--> statement-breakpoint
CREATE TABLE "agent_run" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"task_id" uuid NOT NULL,
	"agent_id" uuid NOT NULL,
	"scope_event_id" uuid,
	"runner" text NOT NULL,
	"executor" "run_executor" NOT NULL,
	"state" "run_state" DEFAULT 'running' NOT NULL,
	"external_ref" text,
	"lease_until" timestamp with time zone NOT NULL,
	"deadline" timestamp with time zone NOT NULL,
	"cancel_requested_at" timestamp with time zone,
	"ended_at" timestamp with time zone,
	"summary" text,
	"evidence" text,
	"branch" text,
	"url" text
);
--> statement-breakpoint
ALTER TABLE "agent_run" ADD CONSTRAINT "agent_run_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "agent_run" ADD CONSTRAINT "agent_run_agent_id_actor_id_fk" FOREIGN KEY ("agent_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "agent_run_task_id_created_at_index" ON "agent_run" USING btree ("task_id","created_at");--> statement-breakpoint
CREATE INDEX "agent_run_state_lease_until_index" ON "agent_run" USING btree ("state","lease_until");--> statement-breakpoint
CREATE UNIQUE INDEX "agent_run_one_running_per_task" ON "agent_run" USING btree ("task_id") WHERE "agent_run"."state" = 'running';