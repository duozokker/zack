import { createFileRoute } from "@tanstack/react-router";
import { meetingsSetup } from "../server/http.server";

export const Route = createFileRoute("/meetings-setup.md")({
  server: { handlers: { GET: ({ request }) => meetingsSetup(request) } },
});
