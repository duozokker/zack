import { createFileRoute } from "@tanstack/react-router";
import { receiveSlack } from "../../../server/slack/handlers";

export const Route = createFileRoute("/api/slack/events")({
  server: {
    handlers: { POST: ({ request }) => receiveSlack(request, "events") },
  },
});
