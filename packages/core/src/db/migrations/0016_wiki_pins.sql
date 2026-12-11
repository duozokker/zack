ALTER TYPE "public"."event_entity" ADD VALUE 'doc_pin';--> statement-breakpoint
CREATE TABLE "doc_pin" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"doc_id" uuid NOT NULL,
	"actor_id" uuid NOT NULL
);
--> statement-breakpoint
ALTER TABLE "doc_pin" ADD CONSTRAINT "doc_pin_doc_id_doc_id_fk" FOREIGN KEY ("doc_id") REFERENCES "public"."doc"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "doc_pin" ADD CONSTRAINT "doc_pin_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
CREATE UNIQUE INDEX "doc_pin_doc_id_actor_id_index" ON "doc_pin" USING btree ("doc_id","actor_id");--> statement-breakpoint
CREATE INDEX "doc_pin_actor_id_index" ON "doc_pin" USING btree ("actor_id");