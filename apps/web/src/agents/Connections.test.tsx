import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { LanguageProvider } from "../i18n";
import { opKey } from "../lib/api";
import { Connections } from "./Connections";

vi.mock("../shell/data", () => ({
  useMe: () => ({ id: "toni", handle: "toni", role: "owner" }),
  useActors: () => ({ agents: [{ handle: "demo-agent", ownerId: "toni" }] }),
}));

it.each([
  { tokens: [{ lastUsedAt: "2026-12-10T09:00:00Z" }], empty: false },
  { tokens: [], empty: true },
  { tokens: undefined, empty: false },
])(
  "shows the empty state only when the agent has no tokens ($tokens)",
  ({ tokens, empty }) => {
    const client = new QueryClient();
    client.setQueryData(opKey("connection.list", {}), []);
    client.setQueryData(opKey("token.list", { actor: "demo-agent" }), tokens);
    const html = renderToStaticMarkup(
      <LanguageProvider language="de">
        <QueryClientProvider client={client}>
          <Connections />
        </QueryClientProvider>
      </LanguageProvider>,
    );

    expect(html.includes("Noch nichts verbunden")).toBe(empty);
  },
);

it.each([
  ["en", "Use the browser with your sign-ins"],
  ["de", "Browser mit deinen Logins"],
] as const)(
  "draws a stored suggestion for a %s viewer and leaves typed ones as they are",
  (language, browser) => {
    const client = new QueryClient();
    client.setQueryData(opKey("connection.list", {}), [
      {
        id: "c1",
        agent: "demo-agent",
        agentName: "Demo Agent",
        owner: "toni",
        client: "Claude Code",
        verifiedHost: null,
        access: "work",
        createdAt: "2026-12-09T09:00:00Z",
        lastUsedAt: null,
        expiresAt: null,
        // Stored as main stores them: the suggestion's German id.
        capabilities: ["Browser mit deinen Logins", "Eigene Notiz"],
      },
    ]);
    client.setQueryData(opKey("token.list", { actor: "demo-agent" }), []);
    const html = renderToStaticMarkup(
      <LanguageProvider language={language}>
        <QueryClientProvider client={client}>
          <Connections />
        </QueryClientProvider>
      </LanguageProvider>,
    );
    expect(html).toContain(browser);
    expect(html).toContain("Eigene Notiz");
    if (language === "en") expect(html).not.toContain("Browser mit");
  },
);
