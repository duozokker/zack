import { createFileRoute } from "@tanstack/react-router";
import { webManifestResponse } from "../server/manifest.server";

export const Route = createFileRoute("/manifest.webmanifest")({
  server: { handlers: { GET: ({ request }) => webManifestResponse(request) } },
});
