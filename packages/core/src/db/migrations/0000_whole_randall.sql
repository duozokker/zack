CREATE TYPE "public"."actor_kind" AS ENUM('human', 'agent');--> statement-breakpoint
CREATE TYPE "public"."comment_kind" AS ENUM('comment', 'blocker', 'suggestion', 'answer');--> statement-breakpoint
CREATE TYPE "public"."event_entity" AS ENUM('task', 'comment', 'project', 'doc', 'timeline', 'actor', 'source', 'task_link', 'inbox_item', 'api_token', 'file');--> statement-breakpoint
CREATE TYPE "public"."inbox_kind" AS ENUM('assigned', 'draft', 'expiry', 'answer', 'approval', 'suggestion', 'mention');--> statement-breakpoint
CREATE TYPE "public"."link_kind" AS ENUM('blocks', 'relates');--> statement-breakpoint
CREATE TYPE "public"."task_priority" AS ENUM('low', 'mid', 'high');--> statement-breakpoint
CREATE TYPE "public"."role" AS ENUM('owner', 'member');--> statement-breakpoint
CREATE TYPE "public"."project_side" AS ENUM('sales', 'produkt');--> statement-breakpoint
CREATE TYPE "public"."source_kind" AS ENUM('transcript', 'slack', 'mail', 'manual');--> statement-breakpoint
CREATE TYPE "public"."source_status" AS ENUM('processing', 'ready', 'failed');--> statement-breakpoint
CREATE TYPE "public"."task_status" AS ENUM('draft', 'backlog', 'todo', 'doing', 'review', 'done', 'trash');--> statement-breakpoint
CREATE TYPE "public"."project_tier" AS ENUM('firma', 'produkt', 'beratung');--> statement-breakpoint
CREATE TYPE "public"."timeline_kind" AS ENUM('meeting', 'call', 'mail', 'slack', 'commit', 'milestone', 'decision', 'note', 'done');--> statement-breakpoint
CREATE TYPE "public"."event_via" AS ENUM('ui', 'cli', 'mcp', 'api', 'slack', 'system');--> statement-breakpoint
CREATE TYPE "public"."task_weight" AS ENUM('big', 'hard', 'easy');--> statement-breakpoint
CREATE TABLE "account" (
	"id" text PRIMARY KEY NOT NULL,
	"account_id" text NOT NULL,
	"provider_id" text NOT NULL,
	"user_id" text NOT NULL,
	"access_token" text,
	"refresh_token" text,
	"id_token" text,
	"access_token_expires_at" timestamp with time zone,
	"refresh_token_expires_at" timestamp with time zone,
	"scope" text,
	"password" text,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE TABLE "actor" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"kind" "actor_kind" NOT NULL,
	"handle" text NOT NULL,
	"name" text NOT NULL,
	"user_id" text,
	"owner_id" uuid,
	"role" "role" DEFAULT 'member' NOT NULL,
	"color" text,
	"slack_user_id" text,
	"disabled_at" timestamp with time zone,
	CONSTRAINT "actor_handle_unique" UNIQUE("handle"),
	CONSTRAINT "actor_user_id_unique" UNIQUE("user_id"),
	CONSTRAINT "actor_slack_user_id_unique" UNIQUE("slack_user_id")
);
--> statement-breakpoint
CREATE TABLE "api_token" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"name" text NOT NULL,
	"prefix" text NOT NULL,
	"token_hash" text NOT NULL,
	"last_used_at" timestamp with time zone,
	"revoked_at" timestamp with time zone,
	CONSTRAINT "api_token_prefix_unique" UNIQUE("prefix")
);
--> statement-breakpoint
CREATE TABLE "comment" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"task_id" uuid NOT NULL,
	"author_id" uuid NOT NULL,
	"kind" "comment_kind" DEFAULT 'comment' NOT NULL,
	"body" text NOT NULL,
	"patch" jsonb,
	"resolved_at" timestamp with time zone,
	"resolved_by" uuid,
	CONSTRAINT "comment_length" CHECK (length("comment"."body") <= 1500)
);
--> statement-breakpoint
CREATE TABLE "doc" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"slug" text NOT NULL,
	"title" text NOT NULL,
	"body_md" text DEFAULT '' NOT NULL,
	"project_id" uuid,
	"parent_id" uuid,
	"sort" integer DEFAULT 0 NOT NULL,
	"created_by" uuid NOT NULL,
	"updated_by" uuid NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	"archived_at" timestamp with time zone,
	CONSTRAINT "doc_slug_unique" UNIQUE("slug")
);
--> statement-breakpoint
CREATE TABLE "doc_version" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"doc_id" uuid NOT NULL,
	"title" text NOT NULL,
	"body_md" text NOT NULL,
	"actor_id" uuid NOT NULL,
	"at" timestamp with time zone NOT NULL
);
--> statement-breakpoint
CREATE TABLE "event" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"at" timestamp with time zone NOT NULL,
	"actor_id" uuid,
	"via" "event_via" NOT NULL,
	"op" text NOT NULL,
	"entity" "event_entity" NOT NULL,
	"entity_id" uuid NOT NULL,
	"before" jsonb,
	"after" jsonb,
	"changes" jsonb NOT NULL,
	"reverts_id" uuid,
	"summary" text NOT NULL,
	CONSTRAINT "event_reverts_id_unique" UNIQUE("reverts_id")
);
--> statement-breakpoint
CREATE TABLE "file" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"name" text NOT NULL,
	"mime" text NOT NULL,
	"size" integer NOT NULL,
	"data" "bytea" NOT NULL,
	"created_by" uuid NOT NULL,
	CONSTRAINT "file_size" CHECK ("file"."size" = octet_length("file"."data") and "file"."size" <= 10485760)
);
--> statement-breakpoint
CREATE TABLE "inbox_item" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"kind" "inbox_kind" NOT NULL,
	"task_id" uuid,
	"comment_id" uuid,
	"cleared_at" timestamp with time zone,
	"action" text
);
--> statement-breakpoint
CREATE TABLE "project" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"slug" text NOT NULL,
	"name" text NOT NULL,
	"tier" "project_tier" NOT NULL,
	"parent_id" uuid,
	"focus" "project_side",
	"status_text" text,
	"status_at" timestamp with time zone,
	"status_by" uuid,
	"color" text,
	"sort" integer DEFAULT 0 NOT NULL,
	"archived_at" timestamp with time zone,
	CONSTRAINT "project_slug_unique" UNIQUE("slug"),
	CONSTRAINT "project_status_length" CHECK (length("project"."status_text") <= 600)
);
--> statement-breakpoint
CREATE TABLE "session" (
	"id" text PRIMARY KEY NOT NULL,
	"token" text NOT NULL,
	"user_id" text NOT NULL,
	"expires_at" timestamp with time zone NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	"ip_address" text,
	"user_agent" text,
	CONSTRAINT "session_token_unique" UNIQUE("token")
);
--> statement-breakpoint
CREATE TABLE "source" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"kind" "source_kind" NOT NULL,
	"title" text NOT NULL,
	"text" text NOT NULL,
	"meta" jsonb,
	"occurred_at" timestamp with time zone NOT NULL,
	"project_id" uuid,
	"created_by" uuid NOT NULL,
	"status" "source_status" DEFAULT 'processing' NOT NULL,
	"error" text
);
--> statement-breakpoint
CREATE TABLE "task" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"num" integer GENERATED BY DEFAULT AS IDENTITY (sequence name "task_num_seq" INCREMENT BY 1 MINVALUE 1 MAXVALUE 2147483647 START WITH 1 CACHE 1),
	"title" text NOT NULL,
	"body" text,
	"project_id" uuid,
	"side" "project_side",
	"weight" "task_weight" DEFAULT 'easy' NOT NULL,
	"priority" "task_priority" DEFAULT 'mid' NOT NULL,
	"status" "task_status" NOT NULL,
	"assignee_id" uuid,
	"creator_id" uuid NOT NULL,
	"planned_on" date,
	"due_on" date,
	"expires_at" timestamp with time zone,
	"options" text[],
	"answer" text,
	"answer_by" uuid,
	"blocker" text,
	"tags" text[] DEFAULT '{}'::text[] NOT NULL,
	"source_id" uuid,
	"approved_by" uuid,
	"approved_at" timestamp with time zone,
	"done_at" timestamp with time zone,
	"trashed_at" timestamp with time zone,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "task_num_unique" UNIQUE("num"),
	CONSTRAINT "task_text_length" CHECK (length("task"."title") <= 120 and length("task"."body") <= 800)
);
--> statement-breakpoint
CREATE TABLE "task_link" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"from_id" uuid NOT NULL,
	"to_id" uuid NOT NULL,
	"kind" "link_kind" NOT NULL,
	"created_by" uuid NOT NULL,
	CONSTRAINT "link_distinct_tasks" CHECK ("task_link"."from_id" <> "task_link"."to_id")
);
--> statement-breakpoint
CREATE TABLE "timeline_entry" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"project_id" uuid NOT NULL,
	"at" timestamp with time zone NOT NULL,
	"kind" timeline_kind NOT NULL,
	"level" integer DEFAULT 2 NOT NULL,
	"title" text NOT NULL,
	"body" text,
	"source_id" uuid,
	"task_id" uuid,
	"actor_id" uuid NOT NULL,
	CONSTRAINT "timeline_level" CHECK ("timeline_entry"."level" between 1 and 3),
	CONSTRAINT "timeline_text_length" CHECK (length("timeline_entry"."title") <= 120 and length("timeline_entry"."body") <= 400)
);
--> statement-breakpoint
CREATE TABLE "user" (
	"id" text PRIMARY KEY NOT NULL,
	"name" text NOT NULL,
	"email" text NOT NULL,
	"email_verified" boolean DEFAULT false NOT NULL,
	"image" text,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "user_email_unique" UNIQUE("email")
);
--> statement-breakpoint
CREATE TABLE "verification" (
	"id" text PRIMARY KEY NOT NULL,
	"identifier" text NOT NULL,
	"value" text NOT NULL,
	"expires_at" timestamp with time zone NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
ALTER TABLE "account" ADD CONSTRAINT "account_user_id_user_id_fk" FOREIGN KEY ("user_id") REFERENCES "public"."user"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "actor" ADD CONSTRAINT "actor_user_id_user_id_fk" FOREIGN KEY ("user_id") REFERENCES "public"."user"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "actor" ADD CONSTRAINT "actor_owner_id_actor_id_fk" FOREIGN KEY ("owner_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "api_token" ADD CONSTRAINT "api_token_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "comment" ADD CONSTRAINT "comment_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "comment" ADD CONSTRAINT "comment_author_id_actor_id_fk" FOREIGN KEY ("author_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "comment" ADD CONSTRAINT "comment_resolved_by_actor_id_fk" FOREIGN KEY ("resolved_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_parent_id_doc_id_fk" FOREIGN KEY ("parent_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc" ADD CONSTRAINT "doc_updated_by_actor_id_fk" FOREIGN KEY ("updated_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_version" ADD CONSTRAINT "doc_version_doc_id_doc_id_fk" FOREIGN KEY ("doc_id") REFERENCES "public"."doc"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_version" ADD CONSTRAINT "doc_version_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "event" ADD CONSTRAINT "event_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "event" ADD CONSTRAINT "event_reverts_id_event_id_fk" FOREIGN KEY ("reverts_id") REFERENCES "public"."event"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "file" ADD CONSTRAINT "file_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "inbox_item" ADD CONSTRAINT "inbox_item_comment_id_comment_id_fk" FOREIGN KEY ("comment_id") REFERENCES "public"."comment"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "project" ADD CONSTRAINT "project_parent_id_project_id_fk" FOREIGN KEY ("parent_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "project" ADD CONSTRAINT "project_status_by_actor_id_fk" FOREIGN KEY ("status_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session" ADD CONSTRAINT "session_user_id_user_id_fk" FOREIGN KEY ("user_id") REFERENCES "public"."user"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "source" ADD CONSTRAINT "source_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "source" ADD CONSTRAINT "source_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_assignee_id_actor_id_fk" FOREIGN KEY ("assignee_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_creator_id_actor_id_fk" FOREIGN KEY ("creator_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_answer_by_actor_id_fk" FOREIGN KEY ("answer_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_approved_by_actor_id_fk" FOREIGN KEY ("approved_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task_link" ADD CONSTRAINT "task_link_from_id_task_id_fk" FOREIGN KEY ("from_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task_link" ADD CONSTRAINT "task_link_to_id_task_id_fk" FOREIGN KEY ("to_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "task_link" ADD CONSTRAINT "task_link_created_by_actor_id_fk" FOREIGN KEY ("created_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "timeline_entry" ADD CONSTRAINT "timeline_entry_project_id_project_id_fk" FOREIGN KEY ("project_id") REFERENCES "public"."project"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "timeline_entry" ADD CONSTRAINT "timeline_entry_source_id_source_id_fk" FOREIGN KEY ("source_id") REFERENCES "public"."source"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "timeline_entry" ADD CONSTRAINT "timeline_entry_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "timeline_entry" ADD CONSTRAINT "timeline_entry_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "account_user_id_index" ON "account" USING btree ("user_id");--> statement-breakpoint
CREATE INDEX "actor_owner_id_index" ON "actor" USING btree ("owner_id");--> statement-breakpoint
CREATE INDEX "api_token_actor_id_index" ON "api_token" USING btree ("actor_id");--> statement-breakpoint
CREATE INDEX "comment_task_id_created_at_index" ON "comment" USING btree ("task_id","created_at");--> statement-breakpoint
CREATE INDEX "doc_parent_id_index" ON "doc" USING btree ("parent_id");--> statement-breakpoint
CREATE INDEX "doc_project_id_index" ON "doc" USING btree ("project_id");--> statement-breakpoint
CREATE INDEX "doc_version_doc_id_at_index" ON "doc_version" USING btree ("doc_id","at");--> statement-breakpoint
CREATE INDEX "event_entity_entity_id_at_index" ON "event" USING btree ("entity","entity_id","at");--> statement-breakpoint
CREATE INDEX "event_actor_id_at_index" ON "event" USING btree ("actor_id","at");--> statement-breakpoint
CREATE INDEX "event_at_index" ON "event" USING btree ("at");--> statement-breakpoint
CREATE INDEX "inbox_item_actor_id_cleared_at_index" ON "inbox_item" USING btree ("actor_id","cleared_at");--> statement-breakpoint
CREATE INDEX "inbox_item_task_id_kind_cleared_at_index" ON "inbox_item" USING btree ("task_id","kind","cleared_at");--> statement-breakpoint
CREATE INDEX "project_parent_id_index" ON "project" USING btree ("parent_id");--> statement-breakpoint
CREATE INDEX "session_user_id_index" ON "session" USING btree ("user_id");--> statement-breakpoint
CREATE INDEX "source_project_id_index" ON "source" USING btree ("project_id");--> statement-breakpoint
CREATE INDEX "task_assignee_id_status_index" ON "task" USING btree ("assignee_id","status");--> statement-breakpoint
CREATE INDEX "task_project_id_index" ON "task" USING btree ("project_id");--> statement-breakpoint
CREATE INDEX "task_status_planned_on_index" ON "task" USING btree ("status","planned_on");--> statement-breakpoint
CREATE INDEX "task_status_due_on_index" ON "task" USING btree ("status","due_on");--> statement-breakpoint
CREATE INDEX "task_status_expires_at_index" ON "task" USING btree ("status","expires_at");--> statement-breakpoint
CREATE INDEX "task_source_id_index" ON "task" USING btree ("source_id");--> statement-breakpoint
CREATE UNIQUE INDEX "task_link_from_id_to_id_kind_index" ON "task_link" USING btree ("from_id","to_id","kind");--> statement-breakpoint
CREATE INDEX "task_link_to_id_index" ON "task_link" USING btree ("to_id");--> statement-breakpoint
CREATE INDEX "timeline_entry_project_id_at_index" ON "timeline_entry" USING btree ("project_id","at");--> statement-breakpoint
CREATE INDEX "timeline_entry_task_id_index" ON "timeline_entry" USING btree ("task_id");--> statement-breakpoint
CREATE INDEX "verification_identifier_index" ON "verification" USING btree ("identifier");