import { createFileRoute } from "@tanstack/react-router";
import { authRequest } from "../../../server/http.server";

export const Route = createFileRoute("/api/auth/$")({
  server: {
    handlers: {
      GET: ({ request }) => authRequest(request),
      POST: ({ request }) => authRequest(request),
    },
  },
});
