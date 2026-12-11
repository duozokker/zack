import { createFileRoute } from "@tanstack/react-router";
import { authorizationServerMetadata } from "../server/http.server";

// RFC 8414 metadata; the issuer has the /api/auth path, so it lives at the root.
export const Route = createFileRoute("/.well-known/oauth-authorization-server")(
  {
    server: {
      handlers: { GET: ({ request }) => authorizationServerMetadata(request) },
    },
  },
);
