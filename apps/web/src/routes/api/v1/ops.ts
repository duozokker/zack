import { createFileRoute } from "@tanstack/react-router";
import { getOps } from "../../../server/http.server";

export const Route = createFileRoute("/api/v1/ops")({
  server: { handlers: { GET: ({ request }) => getOps(request) } },
});
