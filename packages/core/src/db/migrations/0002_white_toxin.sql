CREATE TABLE "slack_job" (
	"id" text PRIMARY KEY NOT NULL,
	"available_at" timestamp with time zone DEFAULT now() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"payload" jsonb,
	"task_num" integer,
	"attempts" integer DEFAULT 0 NOT NULL
);
--> statement-breakpoint
ALTER TABLE "timeline_entry" ALTER COLUMN "project_id" DROP NOT NULL;--> statement-breakpoint
CREATE INDEX "slack_job_available_at_index" ON "slack_job" USING btree ("available_at") WHERE "slack_job"."payload" is not null;