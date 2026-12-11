import { createFileRoute } from "@tanstack/react-router";
import { upload } from "../../../server/http.server";

export const Route = createFileRoute("/api/v1/files")({
  server: { handlers: { POST: ({ request }) => upload(request) } },
});
