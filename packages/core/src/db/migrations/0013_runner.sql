ALTER TYPE "public"."event_entity" ADD VALUE 'worker' BEFORE 'client';--> statement-breakpoint
CREATE TABLE "worker" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"agent_id" uuid NOT NULL,
	"machine" text NOT NULL,
	"platform" text NOT NULL,
	"harnesses" text[] NOT NULL,
	"capabilities" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"update_problems" text[] DEFAULT ARRAY[]::text[] NOT NULL,
	"version" text NOT NULL,
	"concurrency" integer NOT NULL,
	"daily_cap" integer NOT NULL,
	"allowed_directories" integer NOT NULL,
	"online_since" timestamp with time zone NOT NULL,
	"last_seen" timestamp with time zone NOT NULL,
	"state" text DEFAULT 'ready' NOT NULL
);
--> statement-breakpoint
CREATE TABLE "worker_delivery" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"scope" uuid NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"task_id" uuid NOT NULL,
	"attempt" integer DEFAULT 0 NOT NULL,
	"next_at" timestamp with time zone NOT NULL,
	"delivered_at" timestamp with time zone,
	CONSTRAINT "worker_delivery_scope_unique" UNIQUE("scope")
);
--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "worker_delivery" jsonb;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "run_default" jsonb;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "workspace_run_default" jsonb;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "worker_id" uuid;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "harness" text;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "resume_answer" text;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "turn_lease_id" uuid;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "launched_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "final_message" text;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "output_tail" text;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "provider_run_id" text;--> statement-breakpoint
ALTER TABLE "agent_run" ADD COLUMN "checkout" jsonb;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "uncertain_run_id" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "run_preference" jsonb;--> statement-breakpoint
ALTER TABLE "worker" ADD CONSTRAINT "worker_agent_id_actor_id_fk" FOREIGN KEY ("agent_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "worker_delivery" ADD CONSTRAINT "worker_delivery_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "worker_agent_id_index" ON "worker" USING btree ("agent_id");--> statement-breakpoint
ALTER TABLE "agent_run" ADD CONSTRAINT "agent_run_worker_id_worker_id_fk" FOREIGN KEY ("worker_id") REFERENCES "public"."worker"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "agent_run_worker_id_created_at_index" ON "agent_run" USING btree ("worker_id","created_at");