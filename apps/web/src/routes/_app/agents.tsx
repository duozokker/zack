import { createFileRoute } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import type { ReactNode } from "react";
import { AgentList, allAgentsQuery } from "../../agents/AgentList";
import { Autonomy } from "../../agents/Autonomy";
import { BackgroundAi } from "../../agents/BackgroundAi";
import { ConnectionSnippets, RecentAgentWork } from "../../agents/Connect";
import { Connections } from "../../agents/Connections";
import { PromptHero, promptQuery } from "../../agents/PromptHero";
import { Tokens, tokensQuery } from "../../agents/Tokens";
import { WorkerList } from "../../agents/Workers";
import { useT } from "../../i18n";
import { HandoffLog } from "../../inbox/RequestCards";
import { useAreaOn } from "../../shell/areas";
import { useMe } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";

export const Route = createFileRoute("/_app/agents")({
  validateSearch: (search: Record<string, unknown>): { neu?: true } =>
    search.neu === true ? { neu: true } : {},
  loader: ({ context }) =>
    Promise.all([
      context.queryClient.query(tokensQuery()),
      context.queryClient.query(allAgentsQuery),
      context.queryClient
        .query(promptQuery(context.language))
        .catch(() => null),
    ]),
  head: ({ match }) => ({
    meta: [{ title: translate(match.context.language, "webAgents.pageTitle") }],
  }),
  component: Agents,
});

function Section({
  id,
  title,
  hint,
  children,
}: {
  id: string;
  title: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <section aria-labelledby={id} className="flex flex-col gap-3">
      <div className="px-1">
        <h2 id={id} className="text-title font-semibold text-text">
          {title}
        </h2>
        {hint && <p className="mt-0.5 text-meta text-text-2">{hint}</p>}
      </div>
      {children}
    </section>
  );
}

/** `/agents`: the onboarding handshake, agents and their tokens, recent agent work. */
function Agents() {
  const t = useT();
  const { neu } = Route.useSearch();
  const runner = useAreaOn("runner");
  const me = useMe();
  return (
    <PageColumn>
      <PageHeader title={t("nav.agents")} meta={t("webAgents.intro")} />
      <div className="flex flex-col gap-10">
        <PromptHero />
        <Section
          id="my-agents"
          title={t("webAgents.yourAgents")}
          hint={t("webAgents.yourAgentsHint")}
        >
          <Connections />
          <Autonomy />
          <AgentList requested={neu === true} />
        </Section>
        <Section id="agent-work" title={t("webAgents.recentAgents")}>
          <RecentAgentWork />
          <HandoffLog />
        </Section>
        <details className="group flex flex-col gap-3">
          <summary className="cursor-pointer rounded-control px-1 py-2 text-title font-semibold text-text outline-none focus-visible:outline-2 focus-visible:outline-strom">
            {t("webAgents.advanced")}
            <span className="ml-2 text-meta font-normal text-text-2">
              {t("webAgents.advancedHint")}
            </span>
          </summary>
          <div className="mt-3 flex flex-col gap-10">
            <Section
              id="my-tokens"
              title={t("webAgents.yourTokens")}
              hint={t("webAgents.yourTokensHint")}
            >
              <div className="glass-tile rounded-[18px] px-4 py-2">
                <Tokens />
              </div>
            </Section>
            {runner && (
              <Section id="runner" title={t("webAgents.machines")}>
                <WorkerList />
              </Section>
            )}
            {me.role === "owner" && (
              <Section
                id="background-ai"
                title={t("webAgents.backgroundAi")}
                hint={t("webAgents.backgroundAiHelp")}
              >
                <BackgroundAi />
              </Section>
            )}
            <ConnectionSnippets />
          </div>
        </details>
      </div>
    </PageColumn>
  );
}
