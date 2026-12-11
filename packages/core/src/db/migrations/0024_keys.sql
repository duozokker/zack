ALTER TYPE "public"."event_entity" ADD VALUE 'key_access' BEFORE 'request_secret';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'key_version' BEFORE 'request_secret';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'key_group' BEFORE 'request_secret';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'key_bundle' BEFORE 'request_secret';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'key_lease' BEFORE 'request_secret';--> statement-breakpoint
ALTER TYPE "public"."event_entity" ADD VALUE 'ssh_registration' BEFORE 'request_secret';--> statement-breakpoint
ALTER TYPE "public"."inbox_kind" ADD VALUE 'key_ended';--> statement-breakpoint
CREATE TABLE "key_access" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_id" uuid NOT NULL,
	"bundle_id" uuid,
	"action" text NOT NULL,
	"names" text[] NOT NULL
);
--> statement-breakpoint
CREATE TABLE "key_bundle" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"owner_id" uuid NOT NULL,
	"name" text NOT NULL,
	"purpose" text NOT NULL,
	"variables" text[] NOT NULL,
	"rotation_url" text,
	"machines" text[] NOT NULL,
	"roles" text[] DEFAULT '{}' NOT NULL,
	"groups" uuid[] DEFAULT '{}' NOT NULL,
	"always_ask" boolean DEFAULT false NOT NULL,
	"aliases" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"low_risk" boolean DEFAULT false NOT NULL,
	"revision" integer DEFAULT 1 NOT NULL,
	"standing" uuid[] DEFAULT '{}' NOT NULL,
	"rules" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"archived_at" timestamp with time zone,
	CONSTRAINT "key_bundle_name_unique" UNIQUE("name")
);
--> statement-breakpoint
CREATE TABLE "key_group" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"name" text NOT NULL,
	"members" uuid[] NOT NULL,
	CONSTRAINT "key_group_name_unique" UNIQUE("name")
);
--> statement-breakpoint
CREATE TABLE "key_lease" (
	"vouched" boolean NOT NULL,
	"batch_id" uuid NOT NULL,
	"requester_id" uuid NOT NULL,
	"stage" text NOT NULL,
	"review_id" uuid,
	"owner_approved" boolean DEFAULT false NOT NULL,
	"requested" text[] NOT NULL,
	"selected" text[] NOT NULL,
	"context" jsonb NOT NULL,
	"id" uuid PRIMARY KEY NOT NULL,
	"scope" jsonb NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"bundle_id" uuid NOT NULL,
	"person_id" uuid NOT NULL,
	"revision" integer NOT NULL,
	"machine" text,
	"minutes" integer NOT NULL,
	"automatic" boolean NOT NULL,
	"fetched" text[] DEFAULT '{}' NOT NULL,
	"expires_at" timestamp with time zone,
	"revoked_at" timestamp with time zone,
	"reminded_at" timestamp with time zone
);
--> statement-breakpoint
CREATE TABLE "key_version" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"bundle_id" uuid NOT NULL,
	"name" text NOT NULL,
	"version" integer NOT NULL,
	"ciphertext" text NOT NULL,
	"wrapped" text NOT NULL
);
--> statement-breakpoint
CREATE TABLE "key_workspace" (
	"singleton" boolean PRIMARY KEY DEFAULT true NOT NULL,
	"identity" uuid DEFAULT gen_random_uuid() NOT NULL,
	CONSTRAINT "key_workspace_singleton" CHECK ("key_workspace"."singleton")
);
--> statement-breakpoint
CREATE TABLE "ssh_registration" (
	"id" uuid PRIMARY KEY NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"public_key" text NOT NULL,
	"fingerprint" text NOT NULL,
	"request_id" uuid NOT NULL
);
--> statement-breakpoint
ALTER TABLE "key_access" ADD CONSTRAINT "key_access_actor_id_actor_id_fk" FOREIGN KEY ("actor_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_access" ADD CONSTRAINT "key_access_bundle_id_key_bundle_id_fk" FOREIGN KEY ("bundle_id") REFERENCES "public"."key_bundle"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_bundle" ADD CONSTRAINT "key_bundle_owner_id_actor_id_fk" FOREIGN KEY ("owner_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_lease" ADD CONSTRAINT "key_lease_requester_id_actor_id_fk" FOREIGN KEY ("requester_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_lease" ADD CONSTRAINT "key_lease_bundle_id_key_bundle_id_fk" FOREIGN KEY ("bundle_id") REFERENCES "public"."key_bundle"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_lease" ADD CONSTRAINT "key_lease_person_id_actor_id_fk" FOREIGN KEY ("person_id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "key_version" ADD CONSTRAINT "key_version_bundle_id_key_bundle_id_fk" FOREIGN KEY ("bundle_id") REFERENCES "public"."key_bundle"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "ssh_registration" ADD CONSTRAINT "ssh_registration_id_actor_id_fk" FOREIGN KEY ("id") REFERENCES "public"."actor"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "ssh_registration" ADD CONSTRAINT "ssh_registration_request_id_request_id_fk" FOREIGN KEY ("request_id") REFERENCES "public"."request"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "key_access_actor_id_created_at_index" ON "key_access" USING btree ("actor_id","created_at");--> statement-breakpoint
CREATE UNIQUE INDEX "key_version_bundle_id_name_version_index" ON "key_version" USING btree ("bundle_id","name","version");
--> statement-breakpoint
INSERT INTO "workspace_area" ("area", "enabled") VALUES ('keys', false);
