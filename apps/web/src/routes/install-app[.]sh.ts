import { createFileRoute } from "@tanstack/react-router";
import { desktopInstaller } from "../server/desktop-downloads.server";

export const Route = createFileRoute("/install-app.sh")({
  server: { handlers: { GET: ({ request }) => desktopInstaller(request) } },
});
