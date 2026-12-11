import { createFileRoute } from "@tanstack/react-router";
import { getOpenApi } from "../../../server/http.server";

export const Route = createFileRoute("/api/v1/openapi.json")({
  server: { handlers: { GET: () => getOpenApi() } },
});
