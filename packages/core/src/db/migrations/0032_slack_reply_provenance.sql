ALTER TABLE "agent_run" ADD COLUMN "resume_signal_cursor" bigint;--> statement-breakpoint
ALTER TABLE "agent_signal" ADD COLUMN "actor_id" uuid;--> statement-breakpoint
ALTER TABLE "request" ADD COLUMN "answer_text" text;--> statement-breakpoint
ALTER TABLE "agent_signal" ADD CONSTRAINT "agent_signal_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE set null ON UPDATE no action;