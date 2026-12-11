import { createFileRoute } from "@tanstack/react-router";
import { stream } from "../../../server/http.server";

export const Route = createFileRoute("/api/v1/stream")({
  server: { handlers: { GET: ({ request }) => stream(request) } },
});
