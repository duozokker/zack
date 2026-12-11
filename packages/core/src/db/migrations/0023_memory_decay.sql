CREATE EXTENSION IF NOT EXISTS pg_trgm;--> statement-breakpoint
CREATE TYPE "public"."doc_entry_kind" AS ENUM('note', 'decision', 'learning', 'correction');--> statement-breakpoint
CREATE TYPE "public"."doc_entry_review" AS ENUM('accepted', 'pending', 'rejected', 'reverted');--> statement-breakpoint
CREATE TYPE "public"."doc_kind" AS ENUM('note', 'entity', 'playbook');--> statement-breakpoint
CREATE TYPE "public"."doc_link_target_kind" AS ENUM('doc', 'project', 'task');--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'doc_entry' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'doc_link' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'doc_suggestion' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'memory_settings' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'memory_digest' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'memory_import' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'memory_upkeep_run' BEFORE 'removed_login';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'memory_digest';--> statement-breakpoint
CREATE TABLE "doc_entry" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"doc_id" uuid NOT NULL,
	"at" timestamp with time zone NOT NULL,
	"kind" "doc_entry_kind" DEFAULT 'note' NOT NULL,
	"text" text NOT NULL,
	"source" text NOT NULL,
	"source_ref" text,
	"quote" text,
	"said_by" text,
	"status" text,
	"confidence" numeric,
	"review_state" "doc_entry_review" DEFAULT 'accepted' NOT NULL,
	"reviewed_by" uuid,
	"reviewed_at" timestamp with time zone,
	"import_id" uuid,
	"superseded_by_id" uuid,
	"actor_id" uuid NOT NULL
);
--> statement-breakpoint
CREATE TABLE "doc_link" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"from_doc_id" uuid NOT NULL,
	"target_kind" "doc_link_target_kind" NOT NULL,
	"target_doc_id" uuid,
	"target_project_id" uuid,
	"target_task_id" uuid,
	"raw_target" text NOT NULL,
	"label" text
);
--> statement-breakpoint
CREATE TABLE "doc_suggestion" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"doc_id" uuid NOT NULL,
	"author_id" uuid NOT NULL,
	"recipient_id" uuid NOT NULL,
	"title" text,
	"stand_md" text,
	"agent_notes" text,
	"body_md" text,
	"kind" "doc_kind",
	"playbook" jsonb,
	"base" jsonb NOT NULL,
	"stand_sources" text[],
	"merge_doc_id" uuid,
	"reason" text,
	"import_id" uuid,
	"resolved_at" timestamp with time zone,
	"resolved_by" uuid,
	"resolution" text
);
--> statement-breakpoint
CREATE TABLE "memory_digest" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"day_berlin" date NOT NULL,
	"lines" jsonb NOT NULL,
	"summary_text" text NOT NULL
);
--> statement-breakpoint
CREATE TABLE "memory_import" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"label" text NOT NULL,
	"source_id" uuid,
	"event_id" uuid,
	"stats" jsonb NOT NULL,
	"sidecar" jsonb DEFAULT '[]'::jsonb NOT NULL,
	"reverted_at" timestamp with time zone,
	"reverted_by" uuid
);
--> statement-breakpoint
CREATE TABLE "memory_settings" (
	"id" uuid PRIMARY KEY DEFAULT '00000000-0000-4000-8000-000000000002' NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"project_dormant_days" integer DEFAULT 14 NOT NULL,
	"page_verify_days" integer DEFAULT 180 NOT NULL,
	"playbook_verify_days" integer DEFAULT 90 NOT NULL,
	"stale_fade_grace_days" integer DEFAULT 30 NOT NULL,
	"draft_expire_days" integer DEFAULT 14 NOT NULL,
	"agent_max_pages_per_day" integer DEFAULT 5 NOT NULL,
	"agent_max_suggestions_per_day" integer DEFAULT 10 NOT NULL,
	"stand_max_chars" integer DEFAULT 1800 NOT NULL,
	"agent_notes_max_chars" integer DEFAULT 4000 NOT NULL,
	"oversized_doc_chars" integer DEFAULT 12000 NOT NULL,
	"stand_drift_entries" integer DEFAULT 3 NOT NULL,
	"upkeep_hour_berlin" integer DEFAULT 2 NOT NULL,
	"digest_hour_berlin" integer DEFAULT 8 NOT NULL,
	"rollout_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "memory_settings_singleton" CHECK ("memory_settings"."id" = '00000000-0000-4000-8000-000000000002'::uuid),
	CONSTRAINT "memory_settings_bounds" CHECK ("memory_settings"."project_dormant_days" between 1 and 365 and "memory_settings"."page_verify_days" between 7 and 730 and "memory_settings"."playbook_verify_days" between 7 and 365 and "memory_settings"."stale_fade_grace_days" between 1 and 180 and "memory_settings"."draft_expire_days" between 1 and 180 and "memory_settings"."agent_max_pages_per_day" between 1 and 100 and "memory_settings"."agent_max_suggestions_per_day" between 1 and 200 and "memory_settings"."stand_max_chars" between 300 and 4000 and "memory_settings"."agent_notes_max_chars" between 500 and 12000 and "memory_settings"."oversized_doc_chars" between 2000 and 100000 and "memory_settings"."stand_drift_entries" between 1 and 50 and "memory_settings"."upkeep_hour_berlin" between 0 and 23 and "memory_settings"."digest_hour_berlin" between 0 and 23)
);
--> statement-breakpoint
CREATE TABLE "memory_upkeep_run" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"day_berlin" date NOT NULL,
	"ran_at" timestamp with time zone NOT NULL,
	"summary" jsonb NOT NULL,
	CONSTRAINT "memory_upkeep_run_day_berlin_unique" UNIQUE("day_berlin")
);
--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "kind" "doc_kind" DEFAULT 'note' NOT NULL;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "entity_type" text;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "owner_id" uuid;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "draft" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "stand_md" text;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "stand_updated_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "stand_updated_by" uuid;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "stand_sources" text[] DEFAULT '{}'::text[] NOT NULL;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "agent_notes" text;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "agent_notes_updated_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "agent_notes_updated_by" uuid;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "verified_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "verified_by" uuid;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "verify_every_days" integer;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "stale_flagged_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "faded_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "aliases" text[] DEFAULT '{}'::text[] NOT NULL;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "playbook" jsonb;--> statement-breakpoint
ALTER TABLE "doc" ADD COLUMN "import_id" uuid;--> statement-breakpoint
ALTER TABLE "doc_version" ADD COLUMN "stand_md" text;--> statement-breakpoint
ALTER TABLE "doc_version" ADD COLUMN "agent_notes" text;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD COLUMN "memory_digest_id" uuid;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "dormant_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "project" ADD COLUMN "last_activity_at" timestamp with time zone;--> statement-breakpoint
ALTER TABLE "routine" ADD COLUMN "playbook_doc_id" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "playbook_doc_id" uuid;--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "import_id" uuid;--> statement-breakpoint
ALTER TABLE "doc_entry" ADD CONSTRAINT "doc_entry_doc_id_doc_id_fk" FOREIGN KEY ("doc_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_entry" ADD CONSTRAINT "doc_entry_reviewed_by_actor_id_fk" FOREIGN KEY ("reviewed_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_entry" ADD CONSTRAINT "doc_entry_import_id_memory_import_id_fk" FOREIGN KEY ("import_id") REFERENCES "public"."memory_import"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_entry" ADD CONSTRAINT "doc_entry_superseded_by_id_doc_entry_id_fk" FOREIGN KEY ("superseded_by_id") REFERENCES "public"."doc_entry"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_entry" ADD CONSTRAINT "doc_entry_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_link" ADD CONSTRAINT "doc_link_from_doc_id_doc_id_fk" FOREIGN KEY ("from_doc_id") REFERENCES "public"."doc"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_link" ADD CONSTRAINT "doc_link_target_doc_id_doc_id_fk" FOREIGN KEY ("target_doc_id") REFERENCES "public"."doc"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_link" ADD CONSTRAINT "doc_link_target_project_id_project_id_fk" FOREIGN KEY ("target_project_id") REFERENCES "public"."project"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_link" ADD CONSTRAINT "doc_link_target_task_id_task_id_fk" FOREIGN KEY ("target_task_id") REFERENCES "public"."task"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD CONSTRAINT "doc_suggestion_doc_id_doc_id_fk" FOREIGN KEY ("doc_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD CONSTRAINT "doc_suggestion_author_id_actor_id_fk" FOREIGN KEY ("author_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD CONSTRAINT "doc_suggestion_recipient_id_actor_id_fk" FOREIGN KEY ("recipient_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD CONSTRAINT "doc_suggestion_merge_doc_id_doc_id_fk" FOREIGN KEY ("merge_doc_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD CONSTRAINT "doc_suggestion_import_id_memory_import_id_fk" FOREIGN KEY ("import_id") REFERENCES "public"."memory_import"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_suggestion" ADD CONSTRAINT "doc_suggestion_resolved_by_actor_id_fk" FOREIGN KEY ("resolved_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "memory_digest" ADD CONSTRAINT "memory_digest_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "memory_import" ADD CONSTRAINT "memory_import_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "memory_import" ADD CONSTRAINT "memory_import_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "memory_import" ADD CONSTRAINT "memory_import_event_id_event_id_fk" FOREIGN KEY ("event_id") REFERENCES "public"."event"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "memory_import" ADD CONSTRAINT "memory_import_reverted_by_actor_id_fk" FOREIGN KEY ("reverted_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "doc_entry_doc_id_at_index" ON "doc_entry" USING btree ("doc_id","at");--> statement-breakpoint
CREATE INDEX "doc_entry_import_id_index" ON "doc_entry" USING btree ("import_id");--> statement-breakpoint
CREATE INDEX "doc_entry_review_state_index" ON "doc_entry" USING btree ("review_state");--> statement-breakpoint
CREATE INDEX "doc_entry_search_de" ON "doc_entry" USING gin (to_tsvector('german', "text")) WHERE "doc_entry"."review_state" = 'accepted';--> statement-breakpoint
CREATE INDEX "doc_entry_search_simple" ON "doc_entry" USING gin (to_tsvector('simple', "text")) WHERE "doc_entry"."review_state" = 'accepted';--> statement-breakpoint
CREATE INDEX "doc_link_from_doc_id_index" ON "doc_link" USING btree ("from_doc_id");--> statement-breakpoint
CREATE INDEX "doc_link_target_doc_id_index" ON "doc_link" USING btree ("target_doc_id");--> statement-breakpoint
CREATE INDEX "doc_link_target_project_id_index" ON "doc_link" USING btree ("target_project_id");--> statement-breakpoint
CREATE INDEX "doc_link_target_task_id_index" ON "doc_link" USING btree ("target_task_id");--> statement-breakpoint
CREATE INDEX "doc_suggestion_doc_id_resolved_at_index" ON "doc_suggestion" USING btree ("doc_id","resolved_at");--> statement-breakpoint
CREATE INDEX "doc_suggestion_recipient_id_resolved_at_index" ON "doc_suggestion" USING btree ("recipient_id","resolved_at");--> statement-breakpoint
CREATE INDEX "doc_suggestion_author_id_created_at_index" ON "doc_suggestion" USING btree ("author_id","created_at");--> statement-breakpoint
CREATE UNIQUE INDEX "memory_digest_actor_id_day_berlin_index" ON "memory_digest" USING btree ("actor_id","day_berlin");--> statement-breakpoint
CREATE INDEX "memory_import_created_at_index" ON "memory_import" USING btree ("created_at");--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_owner_id_actor_id_fk" FOREIGN KEY ("owner_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_stand_updated_by_actor_id_fk" FOREIGN KEY ("stand_updated_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_agent_notes_updated_by_actor_id_fk" FOREIGN KEY ("agent_notes_updated_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_verified_by_actor_id_fk" FOREIGN KEY ("verified_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_import_id_memory_import_id_fk" FOREIGN KEY ("import_id") REFERENCES "public"."memory_import"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_memory_digest_id_memory_digest_id_fk" FOREIGN KEY ("memory_digest_id") REFERENCES "public"."memory_digest"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "routine" ADD CONSTRAINT "routine_playbook_doc_id_doc_id_fk" FOREIGN KEY ("playbook_doc_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_playbook_doc_id_doc_id_fk" FOREIGN KEY ("playbook_doc_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_import_id_memory_import_id_fk" FOREIGN KEY ("import_id") REFERENCES "public"."memory_import"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "doc_owner_id_index" ON "doc" USING btree ("owner_id");--> statement-breakpoint
CREATE INDEX "doc_kind_archived_at_faded_at_index" ON "doc" USING btree ("kind","archived_at","faded_at");--> statement-breakpoint
CREATE INDEX "doc_import_id_index" ON "doc" USING btree ("import_id");--> statement-breakpoint
CREATE INDEX "doc_search_de" ON "doc" USING gin (to_tsvector('german', ("title" || ' ' || coalesce("stand_md", '') || ' ' || coalesce("agent_notes", '') || ' ' || left("body_md", 20000))));--> statement-breakpoint
CREATE INDEX "doc_search_simple" ON "doc" USING gin (to_tsvector('simple', ("title" || ' ' || coalesce("stand_md", '') || ' ' || coalesce("agent_notes", '') || ' ' || left("body_md", 20000))));--> statement-breakpoint
CREATE INDEX "doc_title_trgm" ON "doc" USING gin (lower("title") gin_trgm_ops);--> statement-breakpoint
CREATE INDEX "doc_stand_trgm" ON "doc" USING gin (lower(coalesce("stand_md", '')) gin_trgm_ops);--> statement-breakpoint
CREATE INDEX "doc_aliases_gin" ON "doc" USING gin ("aliases");--> statement-breakpoint
CREATE INDEX "task_search_de" ON "task" USING gin (to_tsvector('german', ("title" || ' ' || coalesce("body", ''))));--> statement-breakpoint
CREATE INDEX "task_search_simple" ON "task" USING gin (to_tsvector('simple', ("title" || ' ' || coalesce("body", ''))));--> statement-breakpoint
CREATE INDEX "task_title_trgm" ON "task" USING gin (lower("title") gin_trgm_ops);--> statement-breakpoint
INSERT INTO "memory_settings" ("id") VALUES ('00000000-0000-4000-8000-000000000002') ON CONFLICT DO NOTHING;--> statement-breakpoint
UPDATE "project" SET "last_activity_at" = "activity"."at"
FROM (
  SELECT "project_id", max("at") AS "at"
  FROM (
    SELECT
      coalesce(
        CASE WHEN e."entity" = 'project' THEN e."entity_id"::text END,
        e."after"->>'projectId',
        e."before"->>'projectId',
        (SELECT t."project_id"::text FROM "task" t
          WHERE t."id"::text = coalesce(e."after"->>'taskId', e."before"->>'taskId'))
      ) AS "project_id",
      e."at"
    FROM "event" e
    WHERE e."actor_id" IS NOT NULL AND e."via" <> 'system'
  ) "touched"
  WHERE "project_id" IS NOT NULL
  GROUP BY "project_id"
) "activity"
WHERE "project"."id"::text = "activity"."project_id";
