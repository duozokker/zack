CREATE TYPE "public"."meeting_proposal_kind" AS ENUM('task', 'update', 'decision');--> statement-breakpoint
CREATE TYPE "public"."meeting_proposal_state" AS ENUM('open', 'accepted', 'discarded');--> statement-breakpoint
CREATE TYPE "public"."meeting_provider" AS ENUM('google', 'slack', 'upload');--> statement-breakpoint
CREATE TYPE "public"."meeting_rule" AS ENUM('process', 'ask', 'skip');--> statement-breakpoint
CREATE TYPE "public"."meeting_state" AS ENUM('waiting', 'asking', 'processing', 'agent', 'ready', 'skipped', 'empty');--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'meeting' BEFORE 'workspace_area';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'meeting_connection' BEFORE 'workspace_area';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'meeting_series' BEFORE 'workspace_area';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'meeting_setting' BEFORE 'workspace_area';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'meeting_proposal' BEFORE 'workspace_area';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'meeting' BEFORE 'notice';--> statement-breakpoint
ALTER TYPE "public"."source_status" ADD VALUE 'held';--> statement-breakpoint
CREATE TABLE "meet_space" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"code" text NOT NULL,
	"actor_id" uuid NOT NULL,
	CONSTRAINT "meet_space_code_unique" UNIQUE("code")
);
--> statement-breakpoint
CREATE TABLE "meeting" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"provider" "meeting_provider" NOT NULL,
	"external_id" text NOT NULL,
	"series_id" uuid,
	"title" text NOT NULL,
	"started_at" timestamp with time zone NOT NULL,
	"ended_at" timestamp with time zone,
	"participants" jsonb DEFAULT '[]'::jsonb NOT NULL,
	"external" boolean DEFAULT false NOT NULL,
	"private" boolean DEFAULT false NOT NULL,
	"owner_id" uuid NOT NULL,
	"shared_at" timestamp with time zone,
	"state" "meeting_state" DEFAULT 'waiting' NOT NULL,
	"documents" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"pending" integer DEFAULT 0 NOT NULL,
	"project_id" uuid,
	"source_id" uuid,
	"summary" jsonb,
	"meta" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"arrived_at" timestamp with time zone
);
--> statement-breakpoint
CREATE TABLE "meeting_connection" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"provider" "meeting_provider" NOT NULL,
	"enabled" boolean DEFAULT true NOT NULL,
	"config" jsonb NOT NULL,
	"secret" text,
	"problem" text,
	"checked_at" timestamp with time zone,
	"created_by" uuid NOT NULL,
	CONSTRAINT "meeting_connection_provider_unique" UNIQUE("provider")
);
--> statement-breakpoint
CREATE TABLE "meeting_proposal" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"meeting_id" uuid NOT NULL,
	"kind" "meeting_proposal_kind" NOT NULL,
	"key" text NOT NULL,
	"title_key" text NOT NULL,
	"payload" jsonb NOT NULL,
	"state" "meeting_proposal_state" DEFAULT 'open' NOT NULL,
	"task_id" uuid,
	"decided_by" uuid,
	"decided_at" timestamp with time zone
);
--> statement-breakpoint
CREATE TABLE "meeting_series" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"provider" "meeting_provider" NOT NULL,
	"key" text NOT NULL,
	"owner_id" uuid NOT NULL,
	"project_id" uuid,
	"filed_by" uuid
);
--> statement-breakpoint
CREATE TABLE "meeting_setting" (
	"id" uuid PRIMARY KEY DEFAULT '00000000-0000-4000-8000-000000000002' NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"external_rule" "meeting_rule" DEFAULT 'ask' NOT NULL,
	"private_rule" "meeting_rule" DEFAULT 'skip' NOT NULL,
	"transcript_days" integer DEFAULT 90 NOT NULL,
	CONSTRAINT "meeting_setting_singleton" CHECK ("meeting_setting"."id" = '00000000-0000-4000-8000-000000000002'::uuid),
	CONSTRAINT "meeting_setting_values" CHECK ("meeting_setting"."transcript_days" between 1 and 3650)
);
--> statement-breakpoint
ALTER TABLE "comment" ADD COLUMN "from_meeting" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "event" ADD COLUMN "audience" jsonb;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "meeting_id" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "from_meeting" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "meet_space" ADD CONSTRAINT "meet_space_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting" ADD CONSTRAINT "meeting_series_id_meeting_series_id_fk" FOREIGN KEY ("series_id") REFERENCES "public"."meeting_series"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting" ADD CONSTRAINT "meeting_owner_id_actor_id_fk" FOREIGN KEY ("owner_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting" ADD CONSTRAINT "meeting_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting" ADD CONSTRAINT "meeting_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_connection" ADD CONSTRAINT "meeting_connection_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_proposal" ADD CONSTRAINT "meeting_proposal_meeting_id_meeting_id_fk" FOREIGN KEY ("meeting_id") REFERENCES "public"."meeting"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_proposal" ADD CONSTRAINT "meeting_proposal_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_proposal" ADD CONSTRAINT "meeting_proposal_decided_by_actor_id_fk" FOREIGN KEY ("decided_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_series" ADD CONSTRAINT "meeting_series_owner_id_actor_id_fk" FOREIGN KEY ("owner_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_series" ADD CONSTRAINT "meeting_series_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "meeting_series" ADD CONSTRAINT "meeting_series_filed_by_actor_id_fk" FOREIGN KEY ("filed_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE UNIQUE INDEX "meeting_provider_external_id_index" ON "meeting" USING btree ("provider","external_id");--> statement-breakpoint
CREATE INDEX "meeting_series_id_started_at_index" ON "meeting" USING btree ("series_id","started_at");--> statement-breakpoint
CREATE INDEX "meeting_started_at_index" ON "meeting" USING btree ("started_at");--> statement-breakpoint
CREATE INDEX "meeting_source_id_index" ON "meeting" USING btree ("source_id");--> statement-breakpoint
CREATE UNIQUE INDEX "meeting_proposal_meeting_id_kind_key_index" ON "meeting_proposal" USING btree ("meeting_id","kind","key");--> statement-breakpoint
CREATE INDEX "meeting_proposal_meeting_id_state_index" ON "meeting_proposal" USING btree ("meeting_id","state");--> statement-breakpoint
CREATE UNIQUE INDEX "meeting_series_provider_key_owner_id_index" ON "meeting_series" USING btree ("provider","key","owner_id");--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_meeting_id_meeting_id_fk" FOREIGN KEY ("meeting_id") REFERENCES "public"."meeting"("id") ON DELETE no action ON UPDATE no action;