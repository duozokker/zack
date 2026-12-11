import { createFileRoute } from "@tanstack/react-router";
import { postCode } from "../../../server/http.server";

export const Route = createFileRoute("/api/v1/code")({
  server: { handlers: { POST: ({ request }) => postCode(request) } },
});
