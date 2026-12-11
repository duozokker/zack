ALTER TYPE "public"."event_entity" ADD VALUE 'removed_login';--> statement-breakpoint
CREATE TABLE "removed_login" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"email" text NOT NULL,
	CONSTRAINT "removed_login_email_unique" UNIQUE("email")
);
--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "removed_at" timestamp with time zone;