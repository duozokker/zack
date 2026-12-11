ALTER TABLE "comment" DROP CONSTRAINT "comment_length";--> statement-breakpoint
ALTER TABLE "idea_comment" DROP CONSTRAINT "idea_comment_length";--> statement-breakpoint
ALTER TABLE "project" DROP CONSTRAINT "project_status_length";--> statement-breakpoint
ALTER TABLE "task" DROP CONSTRAINT "task_text_length";--> statement-breakpoint
ALTER TABLE "timeline_entry" DROP CONSTRAINT "timeline_text_length";