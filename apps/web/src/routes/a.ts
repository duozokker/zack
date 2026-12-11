import { createFileRoute } from "@tanstack/react-router";
import { agentLink } from "../server/http.server";

/** The bare link a human gives any agent: text for agents, the app for people. */
export const Route = createFileRoute("/a")({
  server: { handlers: { GET: ({ request }) => agentLink(request) } },
});
