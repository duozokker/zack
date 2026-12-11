CREATE TABLE "idempotency_key" (
	"actor_id" uuid NOT NULL,
	"key" text NOT NULL,
	"op" text NOT NULL,
	"fingerprint" text NOT NULL,
	"result" jsonb NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	CONSTRAINT "idempotency_key_actor_id_key_pk" PRIMARY KEY("actor_id","key")
);
--> statement-breakpoint
ALTER TABLE "task" ADD COLUMN "unconfirmed" boolean DEFAULT false NOT NULL;--> statement-breakpoint
ALTER TABLE "idempotency_key" ADD CONSTRAINT "idempotency_key_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "idempotency_key_created_at_index" ON "idempotency_key" USING btree ("created_at");--> statement-breakpoint
-- Agents' notes for their own work written before records existed: give
-- each the record expiry, counted from now so a person still has a week.
UPDATE "task" AS t SET "expires_at" = now() + interval '7 days'
FROM "actor" AS c, "actor" AS a
WHERE t."status" = 'draft' AND t."source_id" IS NULL AND t."expires_at" IS NULL
  AND c."id" = t."creator_id" AND a."id" = t."assignee_id"
  AND c."kind" = 'agent' AND a."kind" = 'agent'
  AND (a."id" = c."id" OR (c."owner_id" IS NOT NULL AND a."owner_id" = c."owner_id"));
