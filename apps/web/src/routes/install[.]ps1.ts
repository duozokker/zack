import { createFileRoute } from "@tanstack/react-router";
import { install } from "../server/http.server";

export const Route = createFileRoute("/install.ps1")({
  server: {
    handlers: { GET: ({ request }) => install(request, "ps1") },
  },
});
