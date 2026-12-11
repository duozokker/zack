import { createFileRoute } from "@tanstack/react-router";
import { authRequest } from "../server/http.server";

// RFC 9728 protected resource metadata for /mcp (served by Better Auth).
export const Route = createFileRoute("/.well-known/oauth-protected-resource/$")(
  {
    server: { handlers: { GET: ({ request }) => authRequest(request) } },
  },
);
