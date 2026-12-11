import { createFileRoute } from "@tanstack/react-router";
import { pair } from "../../../server/http.server";

/** A copied prompt's pairing code for a connection; see pair.server.ts. */
export const Route = createFileRoute("/api/v1/pair")({
  server: { handlers: { POST: ({ request }) => pair(request) } },
});
