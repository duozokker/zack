import { createFileRoute } from "@tanstack/react-router";
import { cliArtifact } from "../server/cli.server";

export const Route = createFileRoute("/cli/$artifact")({
  server: { handlers: { GET: ({ params }) => cliArtifact(params.artifact) } },
});
