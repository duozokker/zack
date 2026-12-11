import { createFileRoute } from "@tanstack/react-router";
import { getTypes } from "../../../server/http.server";

export const Route = createFileRoute("/api/v1/types.d.ts")({
  server: { handlers: { GET: () => getTypes() } },
});
