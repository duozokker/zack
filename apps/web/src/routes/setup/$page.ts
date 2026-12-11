import { createFileRoute } from "@tanstack/react-router";
import { setupPage } from "../../server/http.server";

/** `/setup/mcp.md`, `/setup/chat.md`, `/setup/http.md`, `/setup/more.md`. */
export const Route = createFileRoute("/setup/$page")({
  server: {
    handlers: { GET: ({ request, params }) => setupPage(request, params.page) },
  },
});
