import { createFileRoute } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useT } from "../../i18n";
import { useMe } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { useTimeSettings } from "../../time/actions";
import { BillingView } from "../../time/Billing";
import { MyTime } from "../../time/Mine";
import { localDate, monday } from "../../time/model";
import { ReportView } from "../../time/Report";
import { TeamTime } from "../../time/TeamTime";
import { useTimer } from "../../time/Timer";
import { TimeSettingsButton } from "../../time/TimeSettings";
import { WeekView } from "../../time/Week";
import { PageTabs } from "../../ui/PageTabs";

export const zeitTabs = [
  { id: "meine", label: "webTime.meineZeit" },
  { id: "team", label: "nav.team", owner: true },
  { id: "abrechnung", label: "webTime.abrechnung", owner: true },
  { id: "auswertung", label: "webTime.auswertung" },
] as const;
// Links from before the redesign still land on the right surface.
const legacy = ["tag", "woche", "kalender"] as const;
export type TimeTab = (typeof zeitTabs)[number]["id"] | (typeof legacy)[number];
type TimeSearch = { tab?: TimeTab; week?: string; person?: string };

export const Route = createFileRoute("/_app/zeit")({
  validateSearch: (search: Record<string, unknown>): TimeSearch => ({
    tab: [...zeitTabs.map(({ id }) => id), ...legacy].find(
      (id) => id === search.tab,
    ),
    week:
      typeof search.week === "string" &&
      /^\d{4}-\d{2}-\d{2}$/.test(search.week) &&
      Number.isFinite(Date.parse(search.week))
        ? monday(search.week)
        : undefined,
    person: typeof search.person === "string" ? search.person : undefined,
  }),
  head: ({ match }) => ({
    meta: [{ title: translate(match.context.language, "webTime.zeitZack") }],
  }),
  component: Zeit,
});

function Zeit() {
  const t = useT();
  const timer = useTimer();
  const me = useMe();
  const { zone } = useTimeSettings();
  const search = Route.useSearch();
  const navigate = Route.useNavigate();
  const today = timer?.today ?? localDate(new Date(), zone);
  const week = search.week ?? monday(today);
  const owner = me.role === "owner";
  const visible = zeitTabs.filter((item) => !("owner" in item) || owner);
  const tab = visible.find(({ id }) => id === search.tab)?.id ?? "meine";
  const setWeek = (next: string) => {
    void navigate({
      search: (previous) => ({
        ...previous,
        week: next === monday(today) ? undefined : next,
      }),
      resetScroll: false,
    });
  };
  // The owner opening someone's week from the Inbox sees that person's grid.
  const other =
    owner &&
    search.tab === "woche" &&
    search.person &&
    search.person !== me.handle
      ? search.person
      : undefined;
  return (
    <PageColumn wide={tab === "auswertung" || tab === "team" || Boolean(other)}>
      <PageHeader
        title={t("nav.time")}
        actions={<TimeSettingsButton />}
        meta={t("webTime.pageDescription")}
        tabs={
          visible.length > 1 ? (
            <PageTabs
              label={t("webTime.zeitansicht")}
              tabs={visible.map(({ id, label }) => ({ id, label: t(label) }))}
              value={tab}
              onChange={(id) =>
                void navigate({
                  search: (previous) => ({ week: previous.week, tab: id }),
                  resetScroll: false,
                })
              }
            />
          ) : undefined
        }
      />
      {other ? (
        <WeekView week={week} setWeek={setWeek} today={today} actor={other} />
      ) : tab === "team" ? (
        <TeamTime
          today={today}
          openReview={
            search.person && search.week
              ? { actor: search.person, week: search.week }
              : undefined
          }
        />
      ) : tab === "abrechnung" ? (
        <BillingView today={today} />
      ) : tab === "auswertung" ? (
        <ReportView today={today} />
      ) : (
        <MyTime today={today} week={week} setWeek={setWeek} />
      )}
    </PageColumn>
  );
}
