import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { formatDayMonth, type Language, t as translate } from "@zack/i18n";
import { useCallback, useEffect } from "react";
import { HistoryFeed, HistoryFilter } from "../../history/HistoryFeed";
import { historyQuery } from "../../history/queries";
import { useLanguage, useT } from "../../i18n";
import { useEchoGuard } from "../../lib/draft";
import { taskIndexQuery } from "../../projects/data";
import { useProjects } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { cx } from "../../ui/cx";
import { IconClose, IconSearch } from "../../ui/icons";

type HistorySearch = {
  suche?: string;
  vorwoche?: true;
  von?: string;
  agents?: true;
  projekt?: string;
  ab?: string;
  bis?: string;
  zeit?: string;
};

const isoDayRe = /^\d{4}-\d{2}-\d{2}$/;
/** A real calendar day: "2026-99-99" has the shape but would throw when formatted. */
const isDay = (value: unknown): value is string => {
  if (typeof value !== "string" || !isoDayRe.test(value)) return false;
  const day = new Date(`${value}T12:00:00Z`);
  return !Number.isNaN(day.getTime()) && day.toISOString().startsWith(value);
};

function formatRangeLabel(
  language: Language,
  ab?: string,
  bis?: string,
  zeit?: string,
) {
  if (zeit) return zeit;
  if (!ab && !bis) return null;
  const fmt = (day: string) =>
    formatDayMonth(language, new Date(`${day}T12:00:00`));
  if (ab && bis && ab === bis) return fmt(ab);
  if (ab && bis) return `${fmt(ab)} – ${fmt(bis)}`;
  if (ab)
    return translate(language, "webRoutes.historyRangeFrom", { date: fmt(ab) });
  return translate(language, "webRoutes.historyRangeUntil", {
    date: fmt(bis as string),
  });
}

export const Route = createFileRoute("/_app/verlauf")({
  validateSearch: (search: Record<string, unknown>): HistorySearch => ({
    suche:
      typeof search.suche === "string"
        ? search.suche.slice(0, fieldLimits.historyQuery)
        : undefined,
    vorwoche: search.vorwoche === true ? true : undefined,
    ...(typeof search.von === "string" && /^[a-z0-9-]+$/.test(search.von)
      ? { von: search.von }
      : {}),
    ...(typeof search.projekt === "string" &&
    /^[a-z0-9][a-z0-9-]{0,79}$/.test(search.projekt)
      ? { projekt: search.projekt }
      : {}),
    ...(search.agents === true || search.agents === "1"
      ? { agents: true }
      : {}),
    ...(isDay(search.ab) ? { ab: search.ab } : {}),
    ...(isDay(search.bis) ? { bis: search.bis } : {}),
    ...(typeof search.zeit === "string" &&
    search.zeit.trim().length > 0 &&
    search.zeit.length <= 60
      ? { zeit: search.zeit.trim() }
      : {}),
  }),
  loaderDeps: ({ search }) => ({
    query: search.suche,
    lastWeek: search.vorwoche,
    actor: search.von,
    agentsOnly: search.agents ?? false,
    project: search.projekt,
    from: search.ab,
    to: search.bis,
  }),
  loader: async ({ context, deps }) => {
    const { queryClient } = context;
    await Promise.all([
      queryClient.infiniteQuery(historyQuery(deps)).catch(() => null),
      queryClient.query(taskIndexQuery).catch(() => null),
    ]);
  },
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webRoutes.historyPageTitle"),
      },
    ],
  }),
  component: Verlauf,
});

/** The search field: it searches while you type, a moment after you stop. */
function SearchField({
  value,
  onChange,
}: {
  value?: string;
  onChange: (next: string | undefined) => void;
}) {
  const t = useT();
  // Follows the address bar only for changes that did not start here; the
  // answer to our own search must not overwrite what was typed since.
  const { text, setText, sending } = useEchoGuard(value);
  const send = (next: string | undefined) => {
    sending(next);
    onChange(next);
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: send is rebuilt every render
  useEffect(() => {
    const next = text.trim() || undefined;
    if (next === value) return;
    const timer = setTimeout(() => send(next), 300);
    return () => clearTimeout(timer);
  }, [text, value]);
  return (
    <label className="well flex h-11 min-w-0 flex-[1_1_220px] items-center gap-2 rounded-full px-3.5 focus-within:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_4px_rgb(111_157_255/0.22)] max-sm:basis-full">
      <IconSearch size={14} className="shrink-0 text-text-3" />
      <input
        type="search"
        data-own-size
        aria-label={t("webRoutes.historySearchAria")}
        maxLength={fieldLimits.historyQuery}
        value={text}
        placeholder={t("webRoutes.historySearchPlaceholder")}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") send(text.trim() || undefined);
        }}
        className="min-w-0 flex-1 bg-transparent text-body text-text outline-none placeholder:text-text-3 max-sm:text-[16px]"
      />
    </label>
  );
}

function Verlauf() {
  const t = useT();
  const language = useLanguage();
  const {
    von,
    agents = false,
    projekt,
    suche,
    vorwoche,
    ab,
    bis,
    zeit,
  } = Route.useSearch();
  const { list } = useProjects();
  const navigate = useNavigate({ from: Route.fullPath });
  const setSearch = useCallback(
    (next: string | undefined) =>
      void navigate({
        search: (previous) => ({ ...previous, suche: next }),
        replace: true,
      }),
    [navigate],
  );
  const range = formatRangeLabel(language, ab, bis, zeit);
  const chip =
    "press flex h-[34px] items-center gap-1.5 rounded-full px-3 text-meta font-medium outline-none transition-colors duration-150 focus-visible:outline-solid pointer-coarse:h-11";
  return (
    <PageColumn>
      <PageHeader title={t("nav.history")} meta={t("webRoutes.historyMeta")} />
      <div className="mb-6 flex flex-wrap items-center gap-2">
        <SearchField value={suche} onChange={setSearch} />
        <select
          aria-label={t("webRoutes.historyRangeAria")}
          value={vorwoche ? "w" : ""}
          className="select-capsule"
          onChange={(e) => {
            const w = e.target.value === "w";
            void navigate({
              search: (p) => ({
                ...p,
                vorwoche: w || undefined,
                ab: undefined,
                bis: undefined,
                zeit: undefined,
              }),
              replace: true,
            });
          }}
        >
          <option value="">{t("webRoutes.historyRangeAll")}</option>
          <option value="w">{t("webRoutes.historyRangeLastWeek")}</option>
        </select>
        <select
          aria-label={t("webRoutes.historyProjectFilterAria")}
          value={projekt ?? ""}
          className="select-capsule max-w-full"
          onChange={(event) => {
            const value = event.currentTarget.value;
            void navigate({
              search: (previous) => ({
                ...previous,
                projekt: value || undefined,
              }),
              replace: true,
            });
          }}
        >
          <option value="">{t("webRoutes.allProjects")}</option>
          {projekt && !list.some((item) => item.slug === projekt) && (
            <option value={projekt}>{projekt}</option>
          )}
          {list.map((item) => (
            <option key={item.id} value={item.slug}>
              {item.name}
            </option>
          ))}
        </select>
        {range && (
          <button
            type="button"
            onClick={() =>
              void navigate({
                search: (previous) => ({
                  ...previous,
                  ab: undefined,
                  bis: undefined,
                  zeit: undefined,
                }),
                replace: true,
              })
            }
            className={cx(
              chip,
              "bg-strom/20 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.6)]",
            )}
          >
            {range}
            <IconClose size={12} className="text-text-2" />
          </button>
        )}
        <HistoryFilter
          actor={von}
          agentsOnly={agents}
          onChange={(next) =>
            void navigate({
              search: (previous) => ({
                ...previous,
                von: next.actor,
                agents: next.agentsOnly || undefined,
              }),
              replace: true,
            })
          }
        />
      </div>
      <HistoryFeed
        query={suche}
        lastWeek={vorwoche}
        actor={von}
        agentsOnly={agents}
        project={projekt}
        from={ab}
        to={bis}
      />
    </PageColumn>
  );
}
