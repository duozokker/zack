CREATE TYPE "public"."time_absence_kind" AS ENUM('vacation', 'sick', 'other');--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_preference' BEFORE 'idea';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_runaway_alert' BEFORE 'idea';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_favourite' BEFORE 'idea';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_absence' BEFORE 'idea';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_suggestion_dismissal' BEFORE 'idea';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'time_reminder' BEFORE 'experiment_due';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'time_runaway' BEFORE 'experiment_due';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'time_budget' BEFORE 'experiment_due';--> statement-breakpoint
CREATE TABLE "time_absence" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"kind" time_absence_kind NOT NULL,
	"from_date" date NOT NULL,
	"to_date" date NOT NULL,
	"half_day" boolean DEFAULT false NOT NULL,
	"note" text,
	"created_by" uuid NOT NULL,
	CONSTRAINT "time_absence_dates" CHECK ("time_absence"."to_date" >= "time_absence"."from_date"),
	CONSTRAINT "time_absence_half_day" CHECK (not "time_absence"."half_day" or "time_absence"."from_date" = "time_absence"."to_date")
);
--> statement-breakpoint
CREATE TABLE "time_budget_alert" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"project_id" uuid NOT NULL,
	"unit" text NOT NULL,
	"period" text NOT NULL,
	"threshold" integer NOT NULL,
	"used_value" bigint NOT NULL,
	"limit_value" bigint NOT NULL,
	"triggered_at" timestamp with time zone NOT NULL,
	CONSTRAINT "time_budget_alert_threshold" CHECK ("time_budget_alert"."threshold" in (75, 90, 100))
);
--> statement-breakpoint
CREATE TABLE "time_favourite" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"project_id" uuid,
	"task_id" uuid,
	"description" text DEFAULT '' NOT NULL,
	"billable" boolean,
	"tags" text[] DEFAULT ARRAY[]::text[] NOT NULL,
	"label" text,
	"sort" integer DEFAULT 0 NOT NULL
);
--> statement-breakpoint
CREATE TABLE "time_preference" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"reminder_enabled" boolean DEFAULT true NOT NULL,
	"work_start" text DEFAULT '09:00' NOT NULL,
	"work_end" text DEFAULT '17:30' NOT NULL,
	"reminder_after_minutes" integer DEFAULT 30 NOT NULL,
	"reminder_max_per_day" integer DEFAULT 3 NOT NULL,
	"cutoff_time" text DEFAULT '20:00',
	"long_run_minutes" integer DEFAULT 480 NOT NULL,
	"holiday_state" text,
	"target_minutes" integer,
	CONSTRAINT "time_preference_actor_id_unique" UNIQUE("actor_id"),
	CONSTRAINT "time_preference_target" CHECK ("time_preference"."target_minutes" between 0 and 1440),
	CONSTRAINT "time_preference_reminder_after" CHECK ("time_preference"."reminder_after_minutes" between 5 and 480),
	CONSTRAINT "time_preference_reminder_max" CHECK ("time_preference"."reminder_max_per_day" between 0 and 20),
	CONSTRAINT "time_preference_long_run" CHECK ("time_preference"."long_run_minutes" between 60 and 1440)
);
--> statement-breakpoint
CREATE TABLE "time_reminder_log" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"day" date NOT NULL,
	"sent_at" timestamp with time zone NOT NULL
);
--> statement-breakpoint
CREATE TABLE "time_runaway_alert" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"time_entry_id" uuid NOT NULL,
	"actor_id" uuid NOT NULL,
	"reason" text NOT NULL,
	"suggested_end_at" timestamp with time zone NOT NULL,
	"alerted_at" timestamp with time zone NOT NULL,
	"resolved_at" timestamp with time zone,
	"resolution" text,
	CONSTRAINT "time_runaway_alert_time_entry_id_unique" UNIQUE("time_entry_id")
);
--> statement-breakpoint
CREATE TABLE "time_suggestion_dismissal" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"day" date NOT NULL,
	"fingerprint" text NOT NULL
);
--> statement-breakpoint
ALTER TABLE "time_settings" ALTER COLUMN "require_project" SET DEFAULT false;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "time_entry_id" uuid;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "project_id" uuid;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "meta" jsonb;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "budget_cents" integer;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "budget_monthly" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "time_entry" ADD COLUMN "invoice_claim" uuid;--> statement-breakpoint
ALTER TABLE "time_settings" ADD COLUMN "holiday_state" text DEFAULT 'BE' NOT NULL;--> statement-breakpoint
ALTER TABLE "time_absence" ADD CONSTRAINT "time_absence_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_absence" ADD CONSTRAINT "time_absence_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_budget_alert" ADD CONSTRAINT "time_budget_alert_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_favourite" ADD CONSTRAINT "time_favourite_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_favourite" ADD CONSTRAINT "time_favourite_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_favourite" ADD CONSTRAINT "time_favourite_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_preference" ADD CONSTRAINT "time_preference_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_reminder_log" ADD CONSTRAINT "time_reminder_log_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_runaway_alert" ADD CONSTRAINT "time_runaway_alert_time_entry_id_time_entry_id_fk" FOREIGN KEY ("time_entry_id") REFERENCES "public"."time_entry"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_runaway_alert" ADD CONSTRAINT "time_runaway_alert_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_suggestion_dismissal" ADD CONSTRAINT "time_suggestion_dismissal_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "time_absence_actor_id_from_date_to_date_index" ON "time_absence" USING btree ("actor_id","from_date","to_date");--> statement-breakpoint
CREATE UNIQUE INDEX "time_budget_alert_unique" ON "time_budget_alert" USING btree ("project_id","unit","period","threshold");--> statement-breakpoint
CREATE INDEX "time_favourite_actor_id_sort_index" ON "time_favourite" USING btree ("actor_id","sort");--> statement-breakpoint
CREATE INDEX "time_reminder_log_actor_id_day_index" ON "time_reminder_log" USING btree ("actor_id","day");--> statement-breakpoint
CREATE INDEX "time_runaway_alert_actor_id_resolved_at_index" ON "time_runaway_alert" USING btree ("actor_id","resolved_at");--> statement-breakpoint
CREATE UNIQUE INDEX "time_suggestion_dismissal_unique" ON "time_suggestion_dismissal" USING btree ("actor_id","day","fingerprint");--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_time_entry_id_time_entry_id_fk" FOREIGN KEY ("time_entry_id") REFERENCES "public"."time_entry"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "time_entry_invoice_claim_index" ON "time_entry" USING btree ("invoice_claim");--> statement-breakpoint
ALTER TABLE "project" ADD CONSTRAINT "project_budget_cents" CHECK ("project"."budget_cents" >= 0);--> statement-breakpoint
-- 0008 seeded the settings row while require_project defaulted to true. Only a
-- workspace whose history shows it switched the setting back on keeps it.
UPDATE "time_settings" SET "require_project" = false WHERE "require_project" = true AND NOT EXISTS (SELECT 1 FROM "event", jsonb_array_elements("event"."changes") AS "change" WHERE "change"->>'entity' = 'time_settings' AND "change"->'before'->>'requireProject' = 'false' AND "change"->'after'->>'requireProject' = 'true');
