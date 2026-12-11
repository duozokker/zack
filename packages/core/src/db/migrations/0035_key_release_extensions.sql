ALTER TABLE "key_lease" ADD COLUMN "connection_id" uuid;--> statement-breakpoint
ALTER TABLE "key_lease" ADD COLUMN "reused_id" uuid;--> statement-breakpoint
ALTER TABLE "key_lease" ADD COLUMN "origin_id" uuid;--> statement-breakpoint
ALTER TABLE "key_lease" ADD CONSTRAINT "key_lease_reused_id_key_lease_id_fk" FOREIGN KEY ("reused_id") REFERENCES "public"."key_lease"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_lease" ADD CONSTRAINT "key_lease_origin_id_key_lease_id_fk" FOREIGN KEY ("origin_id") REFERENCES "public"."key_lease"("id") ON DELETE no action ON UPDATE no action;