CREATE TABLE "harness_session" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"connection_id" uuid NOT NULL,
	"harness" text NOT NULL,
	"session" text NOT NULL,
	"task_id" uuid,
	"thread" text,
	"machine" text NOT NULL,
	"generation" integer DEFAULT 0 NOT NULL,
	"state" text NOT NULL,
	"last_seen" timestamp with time zone NOT NULL
);
--> statement-breakpoint
CREATE TABLE "session_signal" (
	"cursor" bigint NOT NULL,
	"session_id" uuid NOT NULL,
	"recipient" text DEFAULT 'any' NOT NULL,
	"batch" uuid NOT NULL,
	"status" text NOT NULL,
	"reason" text,
	"at" timestamp with time zone NOT NULL,
	CONSTRAINT "session_signal_cursor_recipient_pk" PRIMARY KEY("cursor","recipient")
);
--> statement-breakpoint
CREATE TABLE "session_subject" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"condition" text NOT NULL,
	"satisfied" bigint,
	"agent_id" uuid NOT NULL,
	"subject" uuid NOT NULL,
	"session_id" uuid NOT NULL
);
--> statement-breakpoint
CREATE TABLE "session_wake" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"session_id" uuid NOT NULL,
	"cursor" bigint NOT NULL,
	"at" timestamp with time zone NOT NULL,
	"generation" integer DEFAULT 0 NOT NULL,
	"awaiting_start" boolean DEFAULT false NOT NULL,
	"mode" text NOT NULL,
	"status" text NOT NULL,
	"reason" text
);
--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "wake_after" bigint DEFAULT coalesce(pg_sequence_last_value(pg_get_serial_sequence('agent_signal', 'cursor')::regclass), 0) NOT NULL;--> statement-breakpoint
ALTER TABLE "actor" ADD COLUMN "wake_enabled" boolean DEFAULT true NOT NULL;--> statement-breakpoint
ALTER TABLE "agent_connection" ADD COLUMN "wake_enabled" boolean DEFAULT true NOT NULL;--> statement-breakpoint
ALTER TABLE "harness_session" ADD CONSTRAINT "harness_session_connection_id_agent_connection_id_fk" FOREIGN KEY ("connection_id") REFERENCES "public"."agent_connection"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "harness_session" ADD CONSTRAINT "harness_session_task_id_task_id_fk" FOREIGN KEY ("task_id") REFERENCES "public"."task"("id") ON DELETE set null ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session_signal" ADD CONSTRAINT "session_signal_cursor_agent_signal_cursor_fk" FOREIGN KEY ("cursor") REFERENCES "public"."agent_signal"("cursor") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session_signal" ADD CONSTRAINT "session_signal_session_id_harness_session_id_fk" FOREIGN KEY ("session_id") REFERENCES "public"."harness_session"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session_subject" ADD CONSTRAINT "session_subject_agent_id_actor_id_fk" FOREIGN KEY ("agent_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session_subject" ADD CONSTRAINT "session_subject_session_id_harness_session_id_fk" FOREIGN KEY ("session_id") REFERENCES "public"."harness_session"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session_wake" ADD CONSTRAINT "session_wake_session_id_harness_session_id_fk" FOREIGN KEY ("session_id") REFERENCES "public"."harness_session"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "session_wake" ADD CONSTRAINT "session_wake_cursor_agent_signal_cursor_fk" FOREIGN KEY ("cursor") REFERENCES "public"."agent_signal"("cursor") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE UNIQUE INDEX "harness_session_connection_id_harness_session_index" ON "harness_session" USING btree ("connection_id","harness","session");--> statement-breakpoint
CREATE INDEX "session_signal_session_id_at_index" ON "session_signal" USING btree ("session_id","at");--> statement-breakpoint
CREATE INDEX "session_signal_batch_index" ON "session_signal" USING btree ("batch");--> statement-breakpoint
CREATE UNIQUE INDEX "session_subject_session_id_subject_condition_index" ON "session_subject" USING btree ("session_id","subject","condition") WHERE "session_subject"."satisfied" is null;--> statement-breakpoint
CREATE INDEX "session_subject_agent_id_subject_index" ON "session_subject" USING btree ("agent_id","subject");--> statement-breakpoint
CREATE INDEX "session_subject_satisfied_index" ON "session_subject" USING btree ("satisfied");--> statement-breakpoint
CREATE INDEX "session_wake_session_id_at_index" ON "session_wake" USING btree ("session_id","at");