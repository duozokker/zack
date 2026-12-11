import { createFileRoute } from "@tanstack/react-router";
import { slackManifest } from "../server/http.server";

/** The Slack app manifest, filled in with this server's host. */
export const Route = createFileRoute("/slack-manifest.yaml")({
  server: { handlers: { GET: ({ request }) => slackManifest(request) } },
});
