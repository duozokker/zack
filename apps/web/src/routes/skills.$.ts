import { createFileRoute } from "@tanstack/react-router";
import { skillSet } from "../server/http.server";

export const Route = createFileRoute("/skills/$")({
  server: { handlers: { GET: ({ params }) => skillSet(params._splat ?? "") } },
});
