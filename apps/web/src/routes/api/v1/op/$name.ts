import { createFileRoute } from "@tanstack/react-router";
import { postOp } from "../../../../server/http.server";

export const Route = createFileRoute("/api/v1/op/$name")({
  server: {
    handlers: { POST: ({ request, params }) => postOp(request, params.name) },
  },
});
