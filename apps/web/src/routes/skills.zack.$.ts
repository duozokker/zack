import { createFileRoute } from "@tanstack/react-router";
import { skill } from "../server/http.server";

export const Route = createFileRoute("/skills/zack/$")({
  server: { handlers: { GET: ({ params }) => skill(params._splat ?? "") } },
});
