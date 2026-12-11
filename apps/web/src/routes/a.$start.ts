import { createFileRoute } from "@tanstack/react-router";
import { agentLink } from "../server/http.server";

/** `/a/Z-12`, `/a/I-3`, `/a/next`: the bare link with a starting point. */
export const Route = createFileRoute("/a/$start")({
  server: {
    handlers: {
      GET: ({ request, params }) => agentLink(request, params.start),
    },
  },
});
