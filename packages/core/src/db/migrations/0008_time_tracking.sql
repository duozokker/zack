CREATE TYPE "public"."time_rounding_mode" AS ENUM('up', 'nearest');--> statement-breakpoint
CREATE TYPE "public"."time_source" AS ENUM('timer', 'manual', 'import', 'agent');--> statement-breakpoint
CREATE TYPE "public"."time_week_state" AS ENUM('open', 'submitted', 'approved', 'rejected');--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'client';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_settings';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_week';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'time_entry';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'time_submitted';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'time_rejected';--> statement-breakpoint
CREATE TABLE "client" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"name" text NOT NULL,
	"note" text,
	"address" text,
	"rounding_minutes" integer,
	"archived_at" timestamp with time zone,
	"external_ref" text,
	CONSTRAINT "client_external_ref_unique" UNIQUE("external_ref"),
	CONSTRAINT "client_rounding_minutes" CHECK ("client"."rounding_minutes" in (0, 6, 15))
);
--> statement-breakpoint
CREATE TABLE "time_entry" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"project_id" uuid,
	"task_id" uuid,
	"description" text DEFAULT '' NOT NULL,
	"started_at" timestamp with time zone NOT NULL,
	"ended_at" timestamp with time zone,
	"billable" boolean NOT NULL,
	"tags" text[] DEFAULT ARRAY[]::text[] NOT NULL,
	"rate_cents" integer,
	"cost_rate_cents" integer,
	"source" time_source NOT NULL,
	"external_ref" text,
	"created_by" uuid NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	"invoice_ref" text,
	"invoiced_at" timestamp with time zone,
	"invoice_billed_seconds" bigint,
	"invoice_amount_cents" bigint,
	"invoice_rounding_minutes" integer,
	"invoice_rounding_mode" time_rounding_mode,
	"recorded_manually" boolean DEFAULT false NOT NULL,
	"import_rate_cents" integer,
	"import_cost_rate_cents" integer,
	"week_id" uuid,
	"cell_date" date,
	"import_fingerprint" text,
	CONSTRAINT "time_entry_external_ref_unique" UNIQUE("external_ref"),
	CONSTRAINT "time_entry_interval" CHECK ("time_entry"."ended_at" > "time_entry"."started_at"),
	CONSTRAINT "time_entry_rates" CHECK ("time_entry"."rate_cents" >= 0 and "time_entry"."cost_rate_cents" >= 0),
	CONSTRAINT "time_entry_invoice" CHECK (("time_entry"."invoice_ref" is null) = ("time_entry"."invoiced_at" is null) and ("time_entry"."invoice_ref" is null or "time_entry"."ended_at" is not null))
);
--> statement-breakpoint
CREATE TABLE "time_settings" (
	"id" uuid PRIMARY KEY DEFAULT '00000000-0000-4000-8000-000000000001' NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"currency" text DEFAULT 'EUR' NOT NULL,
	"default_rate_cents" integer,
	"rounding_minutes" integer DEFAULT 0 NOT NULL,
	"rounding_mode" time_rounding_mode DEFAULT 'up' NOT NULL,
	"daily_capacity_minutes" integer DEFAULT 480 NOT NULL,
	"workdays" integer[] DEFAULT ARRAY[1,2,3,4,5] NOT NULL,
	"week_start" integer DEFAULT 1 NOT NULL,
	"require_project" boolean DEFAULT true NOT NULL,
	"require_description" boolean DEFAULT false NOT NULL,
	"locked_until" date,
	"company_name" text,
	"company_address" text,
	CONSTRAINT "time_settings_singleton" CHECK ("time_settings"."id" = '00000000-0000-4000-8000-000000000001'::uuid),
	CONSTRAINT "time_settings_rounding_minutes" CHECK ("time_settings"."rounding_minutes" in (0, 6, 15)),
	CONSTRAINT "time_settings_rate" CHECK ("time_settings"."default_rate_cents" >= 0),
	CONSTRAINT "time_settings_capacity" CHECK ("time_settings"."daily_capacity_minutes" between 0 and 1440),
	CONSTRAINT "time_settings_workdays" CHECK ("time_settings"."workdays" <@ ARRAY[1,2,3,4,5,6,7]),
	CONSTRAINT "time_settings_week_start" CHECK ("time_settings"."week_start" between 1 and 7)
);
--> statement-breakpoint
CREATE TABLE "time_week" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"week" date NOT NULL,
	"state" time_week_state DEFAULT 'open' NOT NULL,
	"note" text,
	"submitted_at" timestamp with time zone,
	"decided_by" uuid,
	"decided_at" timestamp with time zone,
	"template_rows" jsonb DEFAULT '[]'::jsonb NOT NULL,
	CONSTRAINT "time_week_monday" CHECK (extract(isodow from "time_week"."week") = 1)
);
--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "hourly_rate_cents" integer;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "cost_rate_cents" integer;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "daily_capacity_minutes" integer;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "invite_email" text;--> statement-breakpoint
ALTER TABLE "file" ADD COLUMN "owner_only" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "time_week_id" uuid;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "title" text;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "client_id" uuid;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "billable" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "hourly_rate_cents" integer;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "budget_minutes" integer;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "external_ref" text;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "note" text;--> statement-breakpoint
ALTER TABLE "time_entry" ADD CONSTRAINT "time_entry_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_entry" ADD CONSTRAINT "time_entry_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_entry" ADD CONSTRAINT "time_entry_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_entry" ADD CONSTRAINT "time_entry_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_entry" ADD CONSTRAINT "time_entry_week_id_time_week_id_fk" FOREIGN KEY ("week_id") REFERENCES "public"."time_week"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_week" ADD CONSTRAINT "time_week_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "time_week" ADD CONSTRAINT "time_week_decided_by_actor_id_fk" FOREIGN KEY ("decided_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE UNIQUE INDEX "client_name_ci" ON "client" USING btree (lower("name"));--> statement-breakpoint
CREATE UNIQUE INDEX "time_entry_running_actor" ON "time_entry" USING btree ("actor_id") WHERE "time_entry"."ended_at" is null;--> statement-breakpoint
CREATE INDEX "time_entry_actor_id_started_at_index" ON "time_entry" USING btree ("actor_id","started_at");--> statement-breakpoint
CREATE INDEX "time_entry_started_at_index" ON "time_entry" USING btree ("started_at");--> statement-breakpoint
CREATE INDEX "time_entry_project_id_index" ON "time_entry" USING btree ("project_id");--> statement-breakpoint
CREATE INDEX "time_entry_task_id_index" ON "time_entry" USING btree ("task_id");--> statement-breakpoint
CREATE INDEX "time_entry_week_id_index" ON "time_entry" USING btree ("week_id");--> statement-breakpoint
CREATE UNIQUE INDEX "time_week_actor_id_week_index" ON "time_week" USING btree ("actor_id","week");--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_time_week_id_time_week_id_fk" FOREIGN KEY ("time_week_id") REFERENCES "public"."time_week"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "project" ADD CONSTRAINT "project_client_id_client_id_fk" FOREIGN KEY ("client_id") REFERENCES "public"."client"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE UNIQUE INDEX "actor_invite_email_ci" ON "actor" USING btree (lower("invite_email"));--> statement-breakpoint
CREATE INDEX "project_client_id_index" ON "project" USING btree ("client_id");--> statement-breakpoint
ALTER TABLE "project" ADD CONSTRAINT "project_external_ref_unique" UNIQUE("external_ref");--> statement-breakpoint
ALTER TABLE "actor" ADD CONSTRAINT "actor_time_rates" CHECK ("actor"."hourly_rate_cents" >= 0 and "actor"."cost_rate_cents" >= 0);--> statement-breakpoint
ALTER TABLE "actor" ADD CONSTRAINT "actor_daily_capacity" CHECK ("actor"."daily_capacity_minutes" between 0 and 1440);--> statement-breakpoint
ALTER TABLE "project" ADD CONSTRAINT "project_time_values" CHECK ("project"."hourly_rate_cents" >= 0 and "project"."budget_minutes" >= 0);
--> statement-breakpoint
INSERT INTO "time_settings" DEFAULT VALUES;
