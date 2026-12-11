CREATE TYPE "public"."asset_kind" AS ENUM('produkt', 'kontakt', 'hebel');--> statement-breakpoint
CREATE TYPE "public"."win_kind" AS ENUM('zahlender-kunde', 'lob', 'launch', 'abschluss', 'zahl', 'meilenstein');--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'asset';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'asset_metric';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'portfolio_link';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'win';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'portfolio_suggestion';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'routine';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'routine_run';--> statement-breakpoint
CREATE TABLE "asset" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"created_by" uuid NOT NULL,
	"text_by" uuid NOT NULL,
	"agent_written" boolean DEFAULT false NOT NULL,
	"archived_at" timestamp with time zone,
	"kind" "asset_kind" NOT NULL,
	"status" text,
	"title" text NOT NULL,
	"summary" text DEFAULT '' NOT NULL,
	"notes" text DEFAULT '' NOT NULL,
	"tags" text[] DEFAULT '{}'::text[] NOT NULL,
	"value" integer DEFAULT 3 NOT NULL,
	"effort" integer DEFAULT 3 NOT NULL,
	"confidence" integer DEFAULT 3 NOT NULL,
	"project_id" uuid,
	"relationship" text,
	"use_for" text,
	"last_contact" date,
	"expected_effect" text,
	CONSTRAINT "asset_ratings" CHECK ("asset"."value" between 1 and 5 and "asset"."effort" between 1 and 5 and "asset"."confidence" between 1 and 5),
	CONSTRAINT "asset_state" CHECK (
    ("asset"."kind" = 'produkt' and "asset"."status" is not null and "asset"."status" in ('aktiv', 'läuft von selbst', 'geparkt', 'eingestellt')) or
    ("asset"."kind" = 'kontakt' and "asset"."status" is null) or
    ("asset"."kind" = 'hebel' and "asset"."status" is not null and "asset"."status" in ('idee', 'läuft', 'automatisiert', 'beendet'))
  )
);
--> statement-breakpoint
CREATE TABLE "asset_metric" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"asset_id" uuid NOT NULL,
	"label" text NOT NULL,
	"value" numeric NOT NULL,
	"at" date NOT NULL,
	"created_by" uuid NOT NULL,
	"agent_written" boolean DEFAULT false NOT NULL
);
--> statement-breakpoint
CREATE TABLE "portfolio_link" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"from_ref" text NOT NULL,
	"to_ref" text NOT NULL,
	"label" text NOT NULL,
	"note" text DEFAULT '' NOT NULL,
	"created_by" uuid NOT NULL,
	"agent_written" boolean DEFAULT false NOT NULL,
	CONSTRAINT "portfolio_link_distinct" CHECK ("portfolio_link"."from_ref" <> "portfolio_link"."to_ref")
);
--> statement-breakpoint
CREATE TABLE "portfolio_suggestion" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"author_id" uuid NOT NULL,
	"recipient_id" uuid NOT NULL,
	"op" text NOT NULL,
	"input" jsonb NOT NULL,
	"base" jsonb NOT NULL,
	"title" text NOT NULL,
	"preview" text NOT NULL,
	"source_id" uuid,
	"evidence" text,
	"resolved_at" timestamp with time zone,
	"resolved_by" uuid
);
--> statement-breakpoint
CREATE TABLE "routine" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"created_by" uuid NOT NULL,
	"text_by" uuid NOT NULL,
	"agent_written" boolean DEFAULT false NOT NULL,
	"agent_title" boolean DEFAULT false NOT NULL,
	"agent_body" boolean DEFAULT false NOT NULL,
	"title" text NOT NULL,
	"body" text DEFAULT '' NOT NULL,
	"project_id" uuid NOT NULL,
	"assignee_id" uuid NOT NULL,
	"weight" "task_weight" DEFAULT 'easy' NOT NULL,
	"time" text NOT NULL,
	"weekdays" integer[] DEFAULT '{1,2,3,4,5,6,7}'::integer[] NOT NULL,
	"every_weeks" integer DEFAULT 1 NOT NULL,
	"anchor" date NOT NULL,
	"scheduled_after" timestamp with time zone NOT NULL,
	"scheduled_by" uuid NOT NULL,
	"paused_at" timestamp with time zone,
	"removed_at" timestamp with time zone,
	"asset_id" uuid,
	CONSTRAINT "routine_interval" CHECK ("routine"."every_weeks" between 1 and 52)
);
--> statement-breakpoint
CREATE TABLE "routine_run" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"routine_id" uuid NOT NULL,
	"scheduled_on" date,
	"task_id" uuid,
	"skipped" text,
	CONSTRAINT "routine_run_task_id_unique" UNIQUE("task_id"),
	CONSTRAINT "routine_run_result" CHECK (("routine_run"."task_id" is null) <> ("routine_run"."skipped" is null))
);
--> statement-breakpoint
CREATE TABLE "win" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"created_by" uuid NOT NULL,
	"text_by" uuid NOT NULL,
	"agent_written" boolean DEFAULT false NOT NULL,
	"removed_at" timestamp with time zone,
	"sentence" text NOT NULL,
	"kind" "win_kind" NOT NULL,
	"at" date NOT NULL,
	"contact_id" uuid,
	"of_ref" text,
	"pinned" boolean DEFAULT false NOT NULL,
	"source_id" uuid,
	"evidence" text
);
--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "portfolio_suggestion_id" uuid;--> statement-breakpoint
ALTER TABLE "asset" ADD CONSTRAINT "asset_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "asset" ADD CONSTRAINT "asset_text_by_actor_id_fk" FOREIGN KEY ("text_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "asset" ADD CONSTRAINT "asset_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "asset_metric" ADD CONSTRAINT "asset_metric_asset_id_asset_id_fk" FOREIGN KEY ("asset_id") REFERENCES "public"."asset"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "asset_metric" ADD CONSTRAINT "asset_metric_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "portfolio_link" ADD CONSTRAINT "portfolio_link_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "portfolio_suggestion" ADD CONSTRAINT "portfolio_suggestion_author_id_actor_id_fk" FOREIGN KEY ("author_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "portfolio_suggestion" ADD CONSTRAINT "portfolio_suggestion_recipient_id_actor_id_fk" FOREIGN KEY ("recipient_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "portfolio_suggestion" ADD CONSTRAINT "portfolio_suggestion_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "portfolio_suggestion" ADD CONSTRAINT "portfolio_suggestion_resolved_by_actor_id_fk" FOREIGN KEY ("resolved_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_text_by_actor_id_fk" FOREIGN KEY ("text_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_assignee_id_actor_id_fk" FOREIGN KEY ("assignee_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_scheduled_by_actor_id_fk" FOREIGN KEY ("scheduled_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_asset_id_asset_id_fk" FOREIGN KEY ("asset_id") REFERENCES "public"."asset"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine_run" ADD CONSTRAINT "routine_run_routine_id_routine_id_fk" FOREIGN KEY ("routine_id") REFERENCES "public"."routine"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine_run" ADD CONSTRAINT "routine_run_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "win" ADD CONSTRAINT "win_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "win" ADD CONSTRAINT "win_text_by_actor_id_fk" FOREIGN KEY ("text_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "win" ADD CONSTRAINT "win_contact_id_asset_id_fk" FOREIGN KEY ("contact_id") REFERENCES "public"."asset"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "win" ADD CONSTRAINT "win_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "asset_project_id_index" ON "asset" USING btree ("project_id");--> statement-breakpoint
CREATE INDEX "asset_metric_asset_id_at_index" ON "asset_metric" USING btree ("asset_id","at");--> statement-breakpoint
CREATE UNIQUE INDEX "portfolio_link_from_ref_to_ref_label_index" ON "portfolio_link" USING btree ("from_ref","to_ref","label");--> statement-breakpoint
CREATE INDEX "portfolio_link_to_ref_index" ON "portfolio_link" USING btree ("to_ref");--> statement-breakpoint
CREATE INDEX "routine_asset_id_index" ON "routine" USING btree ("asset_id");--> statement-breakpoint
CREATE UNIQUE INDEX "routine_run_routine_id_scheduled_on_index" ON "routine_run" USING btree ("routine_id","scheduled_on");--> statement-breakpoint
CREATE INDEX "routine_run_routine_id_created_at_index" ON "routine_run" USING btree ("routine_id","created_at");--> statement-breakpoint
CREATE INDEX "win_of_ref_at_index" ON "win" USING btree ("of_ref","at");--> statement-breakpoint
CREATE INDEX "win_contact_id_index" ON "win" USING btree ("contact_id");--> statement-breakpoint
CREATE INDEX "win_at_index" ON "win" USING btree ("at");--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_portfolio_suggestion_id_portfolio_suggestion_id_fk" FOREIGN KEY ("portfolio_suggestion_id") REFERENCES "public"."portfolio_suggestion"("id") ON DELETE no action ON UPDATE no action;
--> statement-breakpoint
UPDATE "routine" SET "agent_title" = "agent_written", "agent_body" = "agent_written" AND "body" <> '';
