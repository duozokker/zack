ALTER TYPE "public"."event_entity" ADD VALUE 'workspace_setting';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'ai_tier';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'notice';--> statement-breakpoint
CREATE TABLE "ai_tier" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"tier" text NOT NULL,
	"model" text NOT NULL,
	"origin" text NOT NULL,
	"resolved_at" timestamp with time zone NOT NULL,
	"checked_at" timestamp with time zone NOT NULL,
	CONSTRAINT "ai_tier_tier_unique" UNIQUE("tier")
);
--> statement-breakpoint
CREATE TABLE "ai_usage" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"at" timestamp with time zone DEFAULT now() NOT NULL,
	"job" text NOT NULL,
	"tier" text NOT NULL,
	"model" text NOT NULL,
	"status" text DEFAULT 'reserved' NOT NULL,
	"input_tokens" integer DEFAULT 0 NOT NULL,
	"cache_read_tokens" integer DEFAULT 0 NOT NULL,
	"cache_write_tokens" integer DEFAULT 0 NOT NULL,
	"output_tokens" integer DEFAULT 0 NOT NULL,
	"cost_micros" bigint NOT NULL,
	"source_id" uuid
);
--> statement-breakpoint
CREATE TABLE "workspace_setting" (
	"id" uuid PRIMARY KEY DEFAULT '00000000-0000-4000-8000-000000000002' NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"ai_budget_cents" integer DEFAULT 3000 NOT NULL,
	"ai_tier_models" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"ai_notices" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"ai_problem" text,
	"ai_problem_at" timestamp with time zone,
	CONSTRAINT "workspace_setting_singleton" CHECK ("workspace_setting"."id" = '00000000-0000-4000-8000-000000000002'::uuid),
	CONSTRAINT "workspace_setting_ai_budget" CHECK ("workspace_setting"."ai_budget_cents" between 0 and 10000000)
);
--> statement-breakpoint
ALTER TABLE "source" ADD COLUMN "handed_off_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "ai_usage" ADD CONSTRAINT "ai_usage_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "ai_usage_at_index" ON "ai_usage" USING btree ("at");--> statement-breakpoint
CREATE INDEX "ai_usage_job_at_index" ON "ai_usage" USING btree ("job","at");--> statement-breakpoint
CREATE INDEX "ai_usage_status_index" ON "ai_usage" USING btree ("status");