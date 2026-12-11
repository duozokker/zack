import { createFileRoute } from "@tanstack/react-router";
import { mcp } from "../server/http.server";

export const Route = createFileRoute("/mcp/readonly")({
  server: {
    handlers: {
      GET: ({ request }) => mcp(request, true),
      POST: ({ request }) => mcp(request, true),
      DELETE: ({ request }) => mcp(request, true),
    },
  },
});
