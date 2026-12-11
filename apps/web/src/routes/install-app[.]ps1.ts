import { createFileRoute } from "@tanstack/react-router";
import { windowsInstaller } from "../server/desktop-downloads.server";

export const Route = createFileRoute("/install-app.ps1")({
  server: { handlers: { GET: ({ request }) => windowsInstaller(request) } },
});
