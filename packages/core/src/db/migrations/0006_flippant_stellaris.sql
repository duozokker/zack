CREATE TABLE "agent_action" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"session_id" uuid,
	"kind" text NOT NULL,
	"actor_id" uuid,
	"op" text NOT NULL,
	"input" jsonb NOT NULL,
	"decline_op" text,
	"decline_input" jsonb,
	"label" text NOT NULL,
	"status" text DEFAULT 'pending' NOT NULL,
	"result" text,
	"decided_by" uuid,
	"decided_at" timestamp with time zone,
	"meta" jsonb
);
--> statement-breakpoint
CREATE TABLE "agent_receipt" (
	"session_id" uuid NOT NULL,
	"turn_id" text NOT NULL,
	"call_id" text NOT NULL,
	"entry" integer,
	"result" text,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "agent_receipt_session_id_call_id_pk" PRIMARY KEY("session_id","call_id")
);
--> statement-breakpoint
CREATE TABLE "agent_session" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"key" text NOT NULL,
	"messages" jsonb DEFAULT '[]'::jsonb NOT NULL,
	"journal" jsonb DEFAULT '{"turns":{},"calls":{}}'::jsonb NOT NULL,
	"locked_by" text,
	"locked_at" timestamp with time zone,
	"lease" integer DEFAULT 0 NOT NULL,
	"stop_requested_at" timestamp with time zone,
	"meta" jsonb,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "agent_session_key_unique" UNIQUE("key")
);
--> statement-breakpoint
CREATE TABLE "slack_member" (
	"actor_id" uuid PRIMARY KEY NOT NULL,
	"slack_user_id" text NOT NULL,
	"digest" boolean DEFAULT false NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "slack_member_slack_user_id_unique" UNIQUE("slack_user_id")
);
--> statement-breakpoint
CREATE TABLE "slack_post" (
	"key" text PRIMARY KEY NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"channel" text NOT NULL,
	"ts" text
);
--> statement-breakpoint
ALTER TABLE "slack_job" ADD COLUMN "state" jsonb;--> statement-breakpoint
ALTER TABLE "agent_action" ADD CONSTRAINT "agent_action_session_id_agent_session_id_fk" FOREIGN KEY ("session_id") REFERENCES "public"."agent_session"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "agent_action" ADD CONSTRAINT "agent_action_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "agent_action" ADD CONSTRAINT "agent_action_decided_by_actor_id_fk" FOREIGN KEY ("decided_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "agent_receipt" ADD CONSTRAINT "agent_receipt_session_id_agent_session_id_fk" FOREIGN KEY ("session_id") REFERENCES "public"."agent_session"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "slack_member" ADD CONSTRAINT "slack_member_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "agent_action_session_id_index" ON "agent_action" USING btree ("session_id");--> statement-breakpoint
CREATE UNIQUE INDEX "agent_receipt_session_id_turn_id_entry_index" ON "agent_receipt" USING btree ("session_id","turn_id","entry") WHERE "agent_receipt"."entry" is not null;