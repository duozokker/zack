import { createFileRoute } from "@tanstack/react-router";
import { setup } from "../server/http.server";

export const Route = createFileRoute("/setup.md")({
  server: { handlers: { GET: ({ request }) => setup(request) } },
});
