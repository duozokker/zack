import { createFileRoute } from "@tanstack/react-router";
import { receiveSlack } from "../../../server/slack/handlers";

export const Route = createFileRoute("/api/slack/interactions")({
  server: {
    handlers: { POST: ({ request }) => receiveSlack(request, "interactions") },
  },
});
