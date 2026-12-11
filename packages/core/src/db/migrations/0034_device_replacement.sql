ALTER TABLE "agent_connection" ADD COLUMN "replaces_connection" uuid;--> statement-breakpoint
ALTER TABLE "device_code" ADD COLUMN "replacement" jsonb;