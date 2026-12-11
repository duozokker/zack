ALTER TYPE "public"."source_kind" ADD VALUE 'voice';--> statement-breakpoint
ALTER TYPE "public"."source_status" ADD VALUE 'untranscribed';--> statement-breakpoint
ALTER TABLE "source" ADD COLUMN "voice_file_id" uuid;--> statement-breakpoint
ALTER TABLE "source" ADD CONSTRAINT "source_voice_file_id_file_id_fk" FOREIGN KEY ("voice_file_id") REFERENCES "public"."file"("id") ON DELETE no action ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "source" ADD CONSTRAINT "source_voice_file_id_unique" UNIQUE("voice_file_id");