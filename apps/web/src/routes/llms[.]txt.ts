import { createFileRoute } from "@tanstack/react-router";
import { llms } from "../server/http.server";

export const Route = createFileRoute("/llms.txt")({
  server: { handlers: { GET: ({ request }) => llms(request) } },
});
