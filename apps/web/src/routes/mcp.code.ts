import { createFileRoute } from "@tanstack/react-router";
import { mcp } from "../server/http.server";

export const Route = createFileRoute("/mcp/code")({
  server: {
    handlers: {
      GET: ({ request }) => mcp(request, false, true),
      POST: ({ request }) => mcp(request, false, true),
      DELETE: ({ request }) => mcp(request, false, true),
    },
  },
});
