CREATE TABLE "workspace_settings" (
	"id" uuid PRIMARY KEY DEFAULT '00000000-0000-4000-8000-000000000002' NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"default_language" text DEFAULT 'en' NOT NULL,
	CONSTRAINT "workspace_settings_singleton" CHECK ("workspace_settings"."id" = '00000000-0000-4000-8000-000000000002'::uuid),
	CONSTRAINT "workspace_settings_language" CHECK ("workspace_settings"."default_language" in ('en', 'de', 'auto'))
);
--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "language" text;--> statement-breakpoint
-- Keep the language of workspaces that already have people.
INSERT INTO "workspace_settings" ("id", "default_language")
SELECT '00000000-0000-4000-8000-000000000002', 'de' WHERE EXISTS (SELECT 1 FROM "actor");
