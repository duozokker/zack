import { createFileRoute } from "@tanstack/react-router";
import { download } from "../../../../server/http.server";

export const Route = createFileRoute("/api/v1/files/$id")({
  server: {
    handlers: { GET: ({ request, params }) => download(request, params.id) },
  },
});
