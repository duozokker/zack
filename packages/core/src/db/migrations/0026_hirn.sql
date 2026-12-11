ALTER TYPE "public"."inbox_kind" ADD VALUE 'doc_change';--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "fixed" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "fact_checked_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "fact_flag" text;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD COLUMN "correction" jsonb;--> statement-breakpoint
-- Pages that exist now count as checked as of their last change; a later change makes them due.
UPDATE "doc" SET "fact_checked_at" = "updated_at";