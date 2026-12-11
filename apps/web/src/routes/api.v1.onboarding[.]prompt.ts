import { createFileRoute } from "@tanstack/react-router";
import { onboardingPrompt } from "../server/http.server";

export const Route = createFileRoute("/api/v1/onboarding.prompt")({
  server: { handlers: { GET: ({ request }) => onboardingPrompt(request) } },
});
