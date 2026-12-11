import { createFileRoute } from "@tanstack/react-router";
import { mcp } from "../server/http.server";

export const Route = createFileRoute("/mcp")({
  server: {
    handlers: {
      GET: ({ request }) => mcp(request),
      POST: ({ request }) => mcp(request),
      DELETE: ({ request }) => mcp(request),
    },
  },
});
