ALTER TYPE "public"."event_entity" ADD VALUE 'push_subscription';--> statement-breakpoint
CREATE TABLE "push_subscription" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"endpoint" text NOT NULL,
	"p256dh" text NOT NULL,
	"auth" text NOT NULL,
	"device" text NOT NULL,
	CONSTRAINT "push_subscription_endpoint_unique" UNIQUE("endpoint")
);
--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "asked_by" uuid;--> statement-breakpoint
ALTER TABLE "push_subscription" ADD CONSTRAINT "push_subscription_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "push_subscription_actor_id_index" ON "push_subscription" USING btree ("actor_id");--> statement-breakpoint
ALTER TABLE "task" ADD CONSTRAINT "task_asked_by_actor_id_fk" FOREIGN KEY ("asked_by") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;