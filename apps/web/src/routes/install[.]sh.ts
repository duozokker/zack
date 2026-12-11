import { createFileRoute } from "@tanstack/react-router";
import { install } from "../server/http.server";

export const Route = createFileRoute("/install.sh")({
  server: {
    handlers: { GET: ({ request }) => install(request, "sh") },
  },
});
