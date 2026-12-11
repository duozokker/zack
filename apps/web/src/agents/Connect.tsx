import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { describe, type Lookup } from "../history/describe";
import { type PlainKey, slot, useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useTaskIndex } from "../projects/data";
import { useActors, useProjects } from "../shell/data";
import { timeAgo } from "../tasks/model";
import { ActorName } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { IconCheck, IconChevron, IconCopy } from "../ui/icons";
import { parseTime } from "../wiki/model";
import { useCopy } from "./copy";

type Snippet = { label: PlainKey; value: string };

const setupPath = "/setup.md";

/**
 * The manual connection lines, read from what `/setup.md` serves, so this
 * page and the agents' playbook never disagree.
 */
export function snippetsFrom(setup: string): Snippet[] {
  const mcp = /(https?:\/\/[^\s)`]+\/mcp)(?![\w/]|\.md)/.exec(setup)?.[1];
  const readonly = /(https?:\/\/[^\s)`]+\/mcp\/readonly)/.exec(setup)?.[1];
  const cli = /(curl -fsSL \S+\/install\.sh \| sh)/.exec(setup)?.[1];
  const powershell = /`(irm [^`]+\/install\.ps1 \| iex)`/.exec(setup)?.[1];
  const connect = /(zack connect --url https?:\/\/[^\s`]+)/.exec(setup)?.[1];
  const skills = /`(ZACK_URL=[^`]+ zack skills install)`/.exec(setup)?.[1];
  return [
    mcp && { label: "webAgents.streamableMcp", value: mcp },
    readonly && { label: "webAgents.readOnlyMcp", value: readonly },
    cli && { label: "webAgents.installMacLinux", value: cli },
    connect && { label: "webAgents.connectAfter", value: connect },
    skills && { label: "webAgents.installSkillOnly", value: skills },
    powershell && { label: "webAgents.installWindows", value: powershell },
  ].filter((s): s is Snippet => Boolean(s));
}

const setupQuery = {
  queryKey: ["setup.md"] as const,
  queryFn: async () => {
    const text = async (response: Response) => {
      if (!response.ok) throw new Error("setup");
      return response.text();
    };
    const pages = await Promise.all([
      fetch("/setup.md").then(text),
      fetch("/setup/mcp.md").then(text),
      fetch("/setup/more.md").then(text),
    ]);
    return snippetsFrom(pages.join("\n"));
  },
  staleTime: Number.POSITIVE_INFINITY,
};

function SnippetRow({ snippet }: { snippet: Snippet }) {
  const t = useT();
  const { copied, copy } = useCopy();
  const label = t(snippet.label);
  return (
    <li className="flex flex-col gap-1.5 py-2">
      <span className="text-meta text-text-2">{label}</span>
      <div className="flex items-center gap-2">
        <code className="well min-w-0 flex-1 overflow-x-auto rounded-[10px] px-3 py-2 font-mono text-[12.5px] whitespace-nowrap text-text">
          {snippet.value}
        </code>
        <Button
          square
          aria-label={
            copied
              ? t("agentsConnect.copied")
              : t("webAgents.copyItem", { label })
          }
          icon={copied ? <IconCheck /> : <IconCopy />}
          onClick={() => void copy(snippet.value)}
        />
      </div>
    </li>
  );
}

/** Remote MCP, read-only MCP and the CLI line, collapsed by default. */
export function ConnectionSnippets() {
  const t = useT();
  const { data: snippets } = useQuery(setupQuery);
  return (
    <details className="glass-tile group rounded-[18px]">
      <summary className="press flex h-12 cursor-default list-none items-center gap-2.5 rounded-[18px] px-4 text-meta font-medium text-text outline-none transition-colors duration-150 select-none hover-fine:text-text focus-visible:outline-solid [&::-webkit-details-marker]:hidden">
        <IconChevron
          size={12}
          className="transition-transform duration-150 ease-[var(--ease-out)] group-open:rotate-90"
        />
        {t("webAgents.manualConnect")}
        <span className="ml-auto font-normal text-text-2 max-sm:hidden">
          {t("webAgents.addressesAndCli")}
        </span>
      </summary>
      <ul className="flex flex-col border-t border-line px-4 pt-1 pb-3">
        {snippets?.map((snippet) => (
          <SnippetRow key={snippet.label} snippet={snippet} />
        ))}
        <li className="pt-2 text-[12.5px] text-text-2">
          {t("webAgents.fullGuide", { link: slot })
            .split(slot)
            .flatMap((part, index) =>
              index === 0
                ? [part]
                : [
                    <a
                      key="setup"
                      href={setupPath}
                      target="_blank"
                      rel="noreferrer"
                      className="text-text underline decoration-contrast/35 underline-offset-2 hover-fine:decoration-text"
                    >
                      {setupPath}
                    </a>,
                    part,
                  ],
            )}
        </li>
      </ul>
    </details>
  );
}

/** The last few things agents did, with a link to the full history. */
export function RecentAgentWork() {
  const t = useT();
  const language = useLanguage();
  const { byId } = useActors();
  const { byId: projects } = useProjects();
  const tasks = useTaskIndex();
  const { data: recent } = useQuery(
    opQuery("history.list", { agentsOnly: true, limit: 6 }),
  );
  const lookup: Lookup = {
    task: (id) => (typeof id === "string" ? tasks.get(id) : undefined),
    project: (id) => (typeof id === "string" ? projects.get(id) : undefined),
    actor: (id) => (typeof id === "string" ? byId.get(id) : undefined),
    event: (id) => recent?.find((event) => event.id === id),
  };
  return (
    <div className="flex flex-col">
      {recent?.length === 0 && (
        <p className="py-3 text-meta text-text-2">
          {t("webAgents.noActivity")}
        </p>
      )}
      <ul className="flex flex-col">
        {recent?.map((event) => {
          const actor = event.actorId ? byId.get(event.actorId) : undefined;
          return (
            <li
              key={event.id}
              className="relative flex min-h-10 items-center gap-3 py-1.5 pl-3.5 before:absolute before:inset-y-1.5 before:left-0 before:w-0.5 before:rounded-full before:[background:var(--schimmer-line)]"
            >
              <span className="min-w-0 flex-1 truncate text-meta text-text">
                {actor ? (
                  <ActorName actor={actor} className="mr-1.5 text-text-2" />
                ) : (
                  <span className="mr-1.5 font-mono text-text-2">
                    {event.actor}
                  </span>
                )}
                {describe(event, lookup, language).text}
              </span>
              <span
                className="shrink-0 text-[12px] text-text-3"
                suppressHydrationWarning
              >
                {timeAgo(
                  new Date(parseTime(event.at)).toISOString(),
                  undefined,
                  language,
                )}
              </span>
            </li>
          );
        })}
      </ul>
      <Link
        to="/verlauf"
        search={{ agents: true }}
        className="mt-2 self-start rounded-control text-meta text-text-2 underline decoration-contrast/25 underline-offset-2 outline-none hover-fine:decoration-text-2 focus-visible:outline-solid"
      >
        {t("webAgents.allHistory")}
      </Link>
    </div>
  );
}
