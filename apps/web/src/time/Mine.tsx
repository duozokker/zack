import { useQuery } from "@tanstack/react-query";
import type { OpInput, OpOutput } from "@zack/core";
import { fieldLimits } from "@zack/core/text-limits";
import { type Language, t as translate } from "@zack/i18n";
import {
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import { type PlainKey, type Translate, useLanguage, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { errorText, opQuery } from "../lib/api";
import { useMe, useProjects } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input } from "../ui/Input";
import { IconChevron, IconClose, IconMore } from "../ui/icons";
import { Menu } from "../ui/Menu";
import { usePhone } from "../ui/media";
import { toast } from "../ui/Toast";
import { Away, awayLabels } from "./Away";
import {
  type Outcome,
  type Step,
  useTimeSettings,
  useTimeWrite,
} from "./actions";
import { CalendarView } from "./Calendar";
import { Split } from "./Day";
import { type LineHandle, phraseOf, TimeLine, usePin } from "./Line";
import {
  clockTime,
  dateTime,
  dayLabel,
  duration,
  type Entry,
  entryLabel,
  freezeReason,
  localDate,
  monday,
  plusDays,
  rangePrefill,
  type Timesheet,
  weekdayLabel,
  weekLabels,
  weekNumber,
} from "./model";
import { type Choice, TaskChoice } from "./TaskChoice";
import { LiveDigits, RunAway, useTimer } from "./Timer";
import { WeekGrid } from "./Week";

// The calendar API identifies statutory holidays by their canonical German names.
const holidayKeys = [
  "desktopTimeHolidays.allSaints",
  "desktopTimeHolidays.ascension",
  "desktopTimeHolidays.assumption",
  "desktopTimeHolidays.boxingDay",
  "desktopTimeHolidays.childrensDay",
  "desktopTimeHolidays.christmas",
  "desktopTimeHolidays.corpusChristi",
  "desktopTimeHolidays.easterMonday",
  "desktopTimeHolidays.easterSunday",
  "desktopTimeHolidays.epiphany",
  "desktopTimeHolidays.goodFriday",
  "desktopTimeHolidays.labourDay",
  "desktopTimeHolidays.liberationAnniversary",
  "desktopTimeHolidays.newYear",
  "desktopTimeHolidays.pentecostMonday",
  "desktopTimeHolidays.pentecostSunday",
  "desktopTimeHolidays.reformation",
  "desktopTimeHolidays.repentance",
  "desktopTimeHolidays.unityDay",
  "desktopTimeHolidays.womensDay",
] as const;

function holidayLabel(name: string | null | undefined, language: Language) {
  if (!name) return null;
  const key = holidayKeys.find((key) => translate("de", key) === name);
  return key ? translate(language, key) : name;
}

type Layout = "liste" | "raster" | "kalender";
const layouts: [Layout, PlainKey][] = [
  ["liste", "webTime.listView"],
  ["raster", "webTime.gridView"],
  ["kalender", "webTime.calendarView"],
];
const layoutKey = "zeit.layout";
const gapSeconds = 30 * 60;
const weekdayIndex = (day: string) => (new Date(day).getUTCDay() + 6) % 7;
/** Meine Zeit: the line, the week, the day. One surface for my time. */
export function MyTime({
  today,
  week,
  setWeek,
}: {
  today: string;
  week: string;
  setWeek: (week: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  const { zone } = useTimeSettings();
  const line = useRef<LineHandle>(null);
  const weekEnd = plusDays(week, 6);
  const [picked, setPicked] = useState(today);
  const day = picked >= week && picked <= weekEnd ? picked : week;
  const [chosen, setLayoutState] = useState<Layout>("liste");
  const [away, setAway] = useState<string>();
  // A phone has room for the list only; the line does what dragging does.
  const layout = usePhone() ? "liste" : chosen;
  useEffect(() => {
    try {
      const saved = localStorage.getItem(layoutKey) as Layout | null;
      if (saved && layouts.some(([id]) => id === saved)) setLayoutState(saved);
    } catch {}
  }, []);
  const setLayout = (next: Layout) => {
    setLayoutState(next);
    try {
      localStorage.setItem(layoutKey, next);
    } catch {}
  };
  const sheet = useQuery(opQuery("time.week", { week })).data;
  const list = useQuery(
    opQuery("time.list", {
      actor: me.handle,
      from: week,
      to: weekEnd,
      limit: 500,
    }),
  );
  // Every entry that touches the day, also one that started the evening before.
  const dayStart = Date.parse(dateTime(`${day}T00:00`, zone, { language }));
  const dayEnd = Date.parse(
    dateTime(`${plusDays(day, 1)}T00:00`, zone, {
      language,
      shiftPastGap: true,
    }),
  );
  const entries = (list.data?.entries ?? []).filter(
    (entry) =>
      Date.parse(entry.startedAt) < dayEnd &&
      (entry.endedAt ? Date.parse(entry.endedAt) : Date.now()) > dayStart,
  );
  const go = (next: string) => {
    if (next < week || next > weekEnd) setWeek(monday(next));
    setPicked(next);
  };
  function arrows(event: KeyboardEvent<HTMLDivElement>) {
    const target = event.target as HTMLElement;
    if (
      target.closest(
        "input, textarea, select, [role=dialog], [role=toolbar]",
      ) ||
      event.altKey ||
      event.metaKey ||
      event.ctrlKey ||
      layout !== "liste"
    )
      return;
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const step = event.key === "ArrowLeft" ? -1 : 1;
    go(plusDays(day, event.shiftKey ? step * 7 : step));
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: arrow keys move days anywhere in the surface.
    <div className="space-y-5" onKeyDown={arrows}>
      <Now line={line} day={day === today ? undefined : day} />
      <HandIn today={today} week={week} show={(next, d) => go(d ?? next)} />
      <section aria-label={t("webTime.woche")} className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-1">
            <Button
              size="sm"
              variant="ghost"
              square
              aria-label={t("webTime.vorigeWoche")}
              icon={<IconChevron className="rotate-180" size={16} />}
              onClick={() => go(plusDays(day, -7))}
            />
            <h2 className="px-1 text-title font-semibold">
              {t("webTime.kw2")} {weekNumber(week)}{" "}
              <span className="ml-2 text-meta font-normal text-text-2 max-sm:hidden">
                {dayLabel(week, undefined, language)} –{" "}
                {dayLabel(weekEnd, undefined, language)}
              </span>
            </h2>
            <Button
              size="sm"
              variant="ghost"
              square
              aria-label={t("webTime.naechsteWoche")}
              icon={<IconChevron size={16} />}
              onClick={() => go(plusDays(day, 7))}
            />
            {week !== monday(today) && (
              <Button size="sm" variant="ghost" onClick={() => go(today)}>
                {t("dates.today")}
              </Button>
            )}
          </div>
          <div className="flex items-center gap-3">
            {sheet && (
              <span className="font-mono text-meta tabular-nums text-text-2">
                <span className="text-text">
                  {duration(sheet.totalSeconds)}
                </span>
                {sheet.target && (
                  <Saldo
                    week={week}
                    target={sheet.target.reduce((sum, item) => sum + item, 0)}
                  />
                )}
                {sheet.state !== "open" && (
                  <span
                    className={cx(
                      "ml-2 font-sans",
                      sheet.state === "approved"
                        ? "text-minze"
                        : sheet.state === "rejected"
                          ? "text-bernstein"
                          : "text-text-2",
                    )}
                  >
                    {t(weekLabels[sheet.state])}
                  </span>
                )}
              </span>
            )}
            {/* biome-ignore lint/a11y/useSemanticElements: a segmented control of buttons. */}
            <div
              className="segmented max-sm:hidden"
              role="group"
              aria-label={t("webTime.ansicht")}
            >
              {layouts.map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  className="segment"
                  aria-pressed={layout === id}
                  onClick={() => setLayout(id)}
                >
                  {t(label)}
                </button>
              ))}
            </div>
            <Menu
              label={t("webTime.woche")}
              trigger={
                <Button
                  size="sm"
                  square
                  variant="ghost"
                  aria-label={t("webTime.mehrZurWoche")}
                  icon={<IconMore size={16} />}
                />
              }
              items={[
                {
                  label: t("webTime.urlaubOderAbwesenheitEintragen"),
                  onSelect: () => setAway(day),
                },
              ]}
            />
          </div>
        </div>
        {sheet?.approval?.note && sheet.state === "rejected" && (
          <p className="text-meta text-bernstein">{sheet.approval.note}</p>
        )}
        {layout === "liste" || !sheet ? (
          <Strip sheet={sheet} today={today} day={day} pick={go} />
        ) : null}
      </section>
      {layout === "raster" ? (
        <WeekGrid key={week} week={week} today={today} />
      ) : layout === "kalender" ? (
        <CalendarView week={week} setWeek={setWeek} today={today} nav={false} />
      ) : (
        <DayList
          key={day}
          day={day}
          today={today}
          entries={entries}
          bounds={[dayStart, dayEnd]}
          loading={list.isPending}
          workday={(sheet?.capacitySeconds[weekdayIndex(day)] ?? 0) > 0}
          target={sheet?.target?.[weekdayIndex(day)] ?? 0}
          off={
            holidayLabel(sheet?.holidays[weekdayIndex(day)], language) ??
            (sheet?.absences[weekdayIndex(day)]
              ? t(
                  awayLabels[
                    sheet.absences[weekdayIndex(day)]?.kind ?? "other"
                  ],
                )
              : null)
          }
          away={(date) => setAway(date)}
          approved={sheet?.state === "approved"}
          week={week}
          fill={(text) => line.current?.fill(text)}
        />
      )}
      <Dialog
        open={Boolean(away)}
        onOpenChange={(open) => !open && setAway(undefined)}
        title={t("webTime.urlaubOderAbwesenheit")}
      >
        {away && <Away day={away} close={() => setAway(undefined)} />}
      </Dialog>
    </div>
  );
}

/** Only for people with target hours: "von 40:00 · Saldo +3:20". */
function Saldo({ week, target }: { week: string; target: number }) {
  const t = useT();
  const me = useMe();
  const person = useQuery(
    opQuery("time.balance", {
      from: week,
      to: plusDays(week, 6),
      actor: me.handle,
    }),
  ).data?.people[0];
  const balance = person?.target ? person.balanceSeconds : undefined;
  return (
    <>
      {" "}
      {t("webTime.von3")} {duration(target)}
      {balance !== undefined && (
        <span className={balance < 0 ? "text-bernstein" : "text-text-2"}>
          {" "}
          {t("webTime.saldo")} {balance < 0 ? "−" : "+"}
          {duration(Math.abs(balance))}
        </span>
      )}
    </>
  );
}

/** The top of the page: the running timer, the question about it, or the line. */
function Now({
  line,
  day,
}: {
  line: React.RefObject<LineHandle | null>;
  day?: string;
}) {
  const language = useLanguage();
  const t = useT();
  const timer = useTimer();
  const projects = useProjects();
  const openTask = useOpenTask();
  const { zone } = useTimeSettings();
  const [switching, setSwitching] = useState(false);
  const entry = timer?.entry ?? null;
  const reminder = useReminder();
  const idle = Boolean(timer && !entry);
  useEffect(() => {
    if (idle && window.innerWidth > 760) line.current?.focus();
  }, [idle, line]);
  if (!timer) return null;
  if (!entry)
    return (
      <TimeLine
        handle={line}
        day={day}
        large
        placeholder={
          reminder
            ? t("webTime.seitLaeuftNichtsWoran", { reminder })
            : undefined
        }
      />
    );
  const overdue = Boolean(timer.runaway);
  return (
    <div className="space-y-3">
      <section
        aria-label={t("webTime.laufenderTimer")}
        className={cx(
          "glass-tile rounded-panel border border-line p-4 sm:p-5",
          overdue && "edge-glut",
        )}
      >
        {overdue ? (
          <RunAway entry={entry} inline />
        ) : (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
            <div className="min-w-0 flex-1">
              <p className="flex items-center gap-2 text-title font-semibold">
                <Bead
                  hue={
                    entry.project ? projects.hue(entry.project.slug) : undefined
                  }
                />
                <span className="truncate">{entryLabel(entry, language)}</span>
              </p>
              <p className="mt-1 flex flex-wrap gap-x-2 text-meta text-text-2">
                <span>{entry.project?.name ?? t("webTime.ohneProjekt")}</span>
                {entry.task && (
                  <button
                    type="button"
                    className="font-mono text-[12px] text-strom"
                    onClick={() => openTask(entry.task?.num ?? 0)}
                  >
                    Z-{entry.task.num}
                  </button>
                )}
                <span>
                  {t("webTime.seit")} {clockTime(entry.startedAt, zone)}
                </span>
              </p>
            </div>
            <span className="font-mono text-[30px] font-semibold leading-none tabular-nums text-strom">
              {timer.clock && (
                <LiveDigits
                  key={entry.startedAt}
                  startedAt={entry.startedAt}
                  clock={timer.clock}
                />
              )}
            </span>
            <div className="flex gap-1.5 max-sm:w-full">
              <Button
                variant="ghost"
                className="max-sm:flex-1"
                aria-expanded={switching}
                onClick={() => setSwitching((value) => !value)}
              >
                {t("webTime.wechseln")}
              </Button>
              <Button
                variant="primary"
                className="max-sm:flex-1"
                shortcut="time.toggle"
                disabled={timer.busy}
                onClick={timer.stop}
              >
                {t("webTime.stoppen")}
              </Button>
            </div>
          </div>
        )}
      </section>
      {(switching || overdue) && (
        <TimeLine
          handle={line}
          day={day}
          autoFocus={switching}
          placeholder={t("webTime.woranArbeitestDuJetzt")}
          onDone={() => setSwitching(false)}
        />
      )}
    </div>
  );
}

/**
 * Inside the person's working hours (`time.preferences`) with nothing running
 * for longer than they chose: since when.
 */
function useReminder() {
  const me = useMe();
  const timer = useTimer();
  const { zone } = useTimeSettings();
  const today = timer?.today ?? localDate(new Date(), zone);
  const prefs = useQuery(opQuery("time.preferences", {})).data;
  const entries =
    useQuery(opQuery("time.list", { actor: me.handle, from: today, to: today }))
      .data?.entries ?? [];
  const last = entries.find((entry) => entry.endedAt);
  if (timer?.entry || !last?.endedAt || !prefs?.reminderEnabled) return null;
  const now = Date.now();
  const clock = clockTime(new Date(now).toISOString(), zone);
  const weekday = new Date(today).getUTCDay();
  if (weekday === 0 || weekday === 6) return null;
  if (clock < prefs.workStart || clock >= prefs.workEnd) return null;
  return now - Date.parse(last.endedAt) > prefs.reminderAfterMinutes * 60000
    ? clockTime(last.endedAt, zone)
    : null;
}

function Strip({
  sheet,
  today,
  day,
  pick,
}: {
  sheet?: Timesheet;
  today: string;
  day: string;
  pick: (day: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const days = sheet?.days ?? [];
  return (
    <div className="grid grid-cols-7 gap-1.5">
      {days.map((date, i) => {
        const seconds = sheet?.dayTotals[i] ?? 0;
        const target = sheet?.target?.[i] ?? 0;
        const absence = sheet?.absences[i];
        // Facts only: a holiday or an absence has a name; nothing is "missing".
        const off =
          holidayLabel(sheet?.holidays[i], language) ??
          (absence
            ? `${t(awayLabels[absence.kind])}${absence.halfDay ? " ½" : ""}`
            : null);
        return (
          <button
            key={date}
            type="button"
            aria-pressed={date === day}
            aria-label={t("webTime.std4", {
              value: weekdayLabel(date, language, "long"),
              dayLabel: dayLabel(date, undefined, language),
              duration: duration(seconds),
              value2: off ? `, ${off}` : "",
            })}
            onClick={() => pick(date)}
            className={cx(
              "press flex min-w-0 flex-col gap-1 rounded-card px-2 pt-2 pb-2 text-left",
              date === day ? "glass-lit" : "hover-fine:bg-fill-1",
            )}
          >
            <span
              className={cx(
                "flex items-baseline justify-between gap-1 text-meta",
                date === today ? "text-strom" : "text-text-2",
              )}
            >
              <span className="font-semibold">
                {weekdayLabel(date, language)}
              </span>
              <span className="text-[12px] max-sm:hidden">
                {Number(date.slice(8, 10))}.
              </span>
            </span>
            <span
              className={cx(
                "font-mono text-[14px] tabular-nums",
                seconds ? "text-text" : "text-text-3",
              )}
            >
              {seconds ? duration(seconds) : "–"}
              {target > 0 && (
                <span className="text-[11.5px] text-text-3 max-sm:hidden">
                  {" "}
                  / {duration(target)}
                </span>
              )}
            </span>
            <span className="min-h-4 truncate text-[11.5px] leading-4 text-text-3">
              {off ?? ""}
            </span>
          </button>
        );
      })}
    </div>
  );
}

/**
 * The last open week with time offers itself: one click hands it in. Never
 * gated by a target; an empty workday is one quiet line.
 */
function HandIn({
  today,
  week,
  show,
}: {
  today: string;
  week: string;
  show: (week: string, day?: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const current = monday(today);
  const candidate = week >= current ? plusDays(current, -7) : week;
  const sheet = useQuery(opQuery("time.week", { week: candidate })).data;
  const { write, busy } = useTimeWrite();
  if (!sheet || (sheet.state !== "open" && sheet.state !== "rejected"))
    return null;
  if (!sheet.totalSeconds || candidate >= current) return null;
  // A workday here is a fact (no weekend, holiday or absence), not a target.
  const empty = sheet.days.filter(
    (date, i) =>
      sheet.capacitySeconds[i] > 0 && !sheet.dayTotals[i] && date < today,
  );
  const label = t("webTime.calendarWeek", { week: weekNumber(candidate) });
  return (
    <section
      aria-label={t("webTime.wocheEinreichen")}
      className="glass-tile flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-panel border border-line px-4 py-3 sm:px-5"
    >
      <p className="min-w-0 text-body">
        <span className="font-semibold">{label}</span>
        <span className="font-mono text-text-2 tabular-nums">
          {" "}
          {t("webTime.std5", { duration: duration(sheet.totalSeconds) })}
        </span>
        {empty.length > 0 && (
          <button
            type="button"
            className="ml-2 text-meta text-text-3 underline-offset-2 hover-fine:underline"
            onClick={() => show(candidate, empty[0])}
          >
            {empty.length === 1
              ? t("webTime.istLeer", {
                  value: weekdayLabel(empty[0], language, "long"),
                })
              : t("webTime.tageLeer", { length: empty.length })}
          </button>
        )}
      </p>
      <Button
        variant="primary"
        disabled={busy}
        onClick={() => {
          void write(
            "time.submit",
            { week: candidate },
            t("webTime.submittedWeekLabel", { label }),
          ).catch((error) => toast.error(errorText(error)));
        }}
      >
        {t("webTime.wocheEinreichen")}
      </Button>
    </section>
  );
}

type Suggestion = OpOutput<"time.suggest_day">["suggestions"][number];
/** "2 übernommen · 1 war schon da · 1 übersprungen: …", one part per outcome. */
function acceptedLabel(
  done: number,
  failed: number,
  outcomes: Outcome[],
  t: Translate,
) {
  const there = outcomes.filter(
    (outcome) =>
      outcome.ok && (outcome.data as { existing?: boolean }).existing,
  ).length;
  const reason = outcomes.find((outcome) => !outcome.ok);
  const parts = [
    done - there
      ? done - there === 1 && outcomes.length === 1
        ? t("webTime.vorschlagUebernommen")
        : t("webTime.suggestionsAccepted", { count: done - there })
      : "",
    there ? t("webTime.suggestionsAlreadyPresent", { count: there }) : "",
    failed && reason && !reason.ok
      ? t("webTime.suggestionsSkipped", {
          count: failed,
          reason: reason.reason,
        })
      : "",
  ];
  return parts.filter(Boolean).join(" · ");
}
type Row =
  | { kind: "entry"; entry: Entry; start: number; end: number }
  | { kind: "gap"; start: number; end: number; before?: Entry }
  | { kind: "suggestion"; item: Suggestion; start: number; end: number };

function DayList({
  day,
  today,
  entries,
  bounds: [dayStart, dayEnd],
  loading,
  workday,
  target,
  off,
  away,
  approved,
  week,
  fill,
}: {
  day: string;
  today: string;
  entries: Entry[];
  bounds: [number, number];
  loading: boolean;
  workday: boolean;
  target: number;
  off: string | null;
  away: (day: string) => void;
  approved: boolean;
  week: string;
  fill: (text: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  const timer = useTimer();
  const { config, zone } = useTimeSettings();
  const { write, writeAll, busy } = useTimeWrite();
  const list = useRef<HTMLDivElement>(null);
  const [editing, setEditing] = useState<string>();
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [choosing, setChoosing] = useState(false);
  const [split, setSplit] = useState<Entry>();
  const pin = usePin();
  // What Zack saw you do that day and nobody tracked yet: dashed, never saved unasked.
  const seen =
    useQuery({
      ...opQuery("time.suggest_day", { date: day, language }),
      enabled: day <= today,
    }).data?.suggestions ?? [];
  const sorted = [...entries].sort((a, b) =>
    a.startedAt.localeCompare(b.startedAt),
  );
  // Only what fits: one thing at a time, never over tracked time. Overlapping
  // suggestions would each become an entry over the same minutes.
  const suggestions: Suggestion[] = [];
  let free = 0;
  for (const item of [...seen].sort((a, b) =>
    a.startedAt.localeCompare(b.startedAt),
  )) {
    const start = Date.parse(item.startedAt);
    const end = Date.parse(item.endedAt);
    const tracked = sorted.some(
      (entry) =>
        start < (entry.endedAt ? Date.parse(entry.endedAt) : Date.now()) &&
        end > Date.parse(entry.startedAt),
    );
    if (start < free || tracked) continue;
    suggestions.push(item);
    free = end;
  }
  const now = Date.now();
  const rows: Row[] = [];
  let previous: { end: number; entry: Entry } | undefined;
  for (const entry of sorted) {
    const start = Math.max(dayStart, Date.parse(entry.startedAt));
    const end = Math.min(
      dayEnd,
      entry.endedAt ? Date.parse(entry.endedAt) : now,
    );
    if (previous && start - previous.end >= gapSeconds * 1000)
      rows.push({
        kind: "gap",
        start: previous.end,
        end: start,
        before: previous.entry,
      });
    rows.push({ kind: "entry", entry, start, end });
    if (!previous || end > previous.end) previous = { end, entry };
  }
  if (
    day === today &&
    previous &&
    !timer?.entry &&
    now - previous.end >= gapSeconds * 1000
  )
    rows.push({
      kind: "gap",
      start: previous.end,
      end: now,
      before: previous.entry,
    });
  for (const item of suggestions)
    rows.push({
      kind: "suggestion",
      item,
      start: Date.parse(item.startedAt),
      end: Date.parse(item.endedAt),
    });
  rows.sort((a, b) => a.start - b.start || (a.kind === "gap" ? -1 : 0));
  // Safe to send again: the server books a suggestion once and rechecks
  // tracked time when it writes. Each one is reported as it turned out.
  const accept = (items: Suggestion[]) =>
    void writeAll(
      items.map(
        (item): Step => ({
          name: "time.add",
          input: {
            project: item.task ? undefined : item.project?.slug,
            task: item.task?.num,
            start: item.startedAt,
            end: item.endedAt,
            description: item.description,
            billable: item.billable,
            suggestion: item.fingerprint,
          },
        }),
      ),
      (done, failed, outcomes) => acceptedLabel(done, failed, outcomes, t),
    );
  const total = rows.reduce(
    (sum, row) =>
      sum + (row.kind === "entry" ? (row.end - row.start) / 1000 : 0),
    0,
  );
  const lastWeekSame = plusDays(day, -7);
  const lastWeek = useQuery({
    ...opQuery("time.list", {
      actor: me.handle,
      from: lastWeekSame,
      to: lastWeekSame,
      finishedOnly: true,
    }),
    enabled: !entries.length && !loading && day <= today && workday,
  }).data?.entries;
  const lock = (entry: Entry) =>
    freezeReason(entry, config, zone, approved ? [week] : [], language);
  const at = (time: number) => clockTime(new Date(time).toISOString(), zone);
  function focusRow(index: number) {
    list.current?.querySelectorAll<HTMLElement>("[data-row]")[index]?.focus();
  }
  // j, k and s come through the shortcut registry and act on the focused row.
  function focusedRow() {
    const rows = [
      ...(list.current?.querySelectorAll<HTMLElement>("[data-row]") ?? []),
    ];
    const index = rows.indexOf(document.activeElement as HTMLElement);
    return index < 0
      ? undefined
      : {
          index,
          entry: entries.find(({ id }) => id === rows[index].dataset.entry),
        };
  }
  useShortcut("list.down", () => {
    const row = focusedRow();
    if (row) focusRow(row.index + 1);
  });
  useShortcut("list.up", () => {
    const row = focusedRow();
    if (row) focusRow(row.index - 1);
  });
  useShortcut("task.start", () => {
    const entry = focusedRow()?.entry;
    if (entry?.endedAt) timer?.continueEntry(entry.id);
  });
  function rowKeys(
    event: KeyboardEvent<HTMLElement>,
    entry: Entry,
    index: number,
  ) {
    if (event.target !== event.currentTarget) return;
    const key = event.key;
    if (key === "ArrowDown") focusRow(index + 1);
    else if (key === "ArrowUp") focusRow(index - 1);
    else if (key === "Enter" && !lock(entry).frozen) setEditing(entry.id);
    else if (key === " ") toggle(entry.id);
    else if ((key === "Backspace" || key === "Delete") && !lock(entry).frozen)
      void write(
        "time.delete",
        { id: entry.id },
        t("webTime.zeitGeloescht"),
      ).catch((error) => toast.error(errorText(error)));
    else return;
    event.preventDefault();
    event.stopPropagation();
  }
  function toggle(id: string) {
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }
  const copyFrom = (source: Entry[], target: string) =>
    source.map(
      (entry): Step => ({
        name: "time.add",
        input: {
          project: entry.project?.slug ?? null,
          task: entry.task?.num ?? null,
          description: entry.description,
          billable: entry.billable,
          start: dateTime(
            `${target}T${clockTime(entry.startedAt, zone)}`,
            zone,
            { language },
          ),
          end: dateTime(
            `${target}T${clockTime(entry.endedAt ?? entry.startedAt, zone)}`,
            zone,
            { language },
          ),
        },
      }),
    );
  const title =
    day === today
      ? t("webTime.heute2", { dayLabel: dayLabel(day, true, language) })
      : day === plusDays(today, -1)
        ? t("webTime.gestern", { dayLabel: dayLabel(day, true, language) })
        : dayLabel(day, true, language);
  let index = -1;
  return (
    <section aria-label={title} className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 px-1">
        <h2 className="text-title font-semibold">{title}</h2>
        <div className="flex flex-wrap items-center justify-end gap-2">
          {entries.length > 1 && (
            <Button
              size="sm"
              variant="ghost"
              className="hover-fine:hidden"
              aria-pressed={choosing}
              onClick={() => {
                setChoosing((value) => !value);
                setSelected(new Set());
              }}
            >
              {choosing ? t("settings.areasDone") : t("webTime.auswaehlen")}
            </Button>
          )}
          {suggestions.length > 1 && (
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => accept(suggestions)}
            >
              {t("webTime.alleUebernehmen", { length: suggestions.length })}
            </Button>
          )}
          <span className="font-mono text-meta tabular-nums text-text-2">
            {target > 0
              ? t("webTime.timeOfTarget", {
                  total: duration(total),
                  target: duration(target),
                })
              : duration(total)}
          </span>
        </div>
      </div>
      {loading ? (
        <p className="px-1 py-4 text-meta text-text-2">
          {t("webTime.zeitWirdGeladen")}
        </p>
      ) : !entries.length && !suggestions.length ? (
        <EmptyDay
          day={day}
          today={today}
          workday={workday}
          off={off}
          away={() => away(day)}
          lastWeek={lastWeek ?? []}
          copy={() =>
            void writeAll(
              copyFrom(lastWeek ?? [], day),
              t("webTime.loggedAsLastWeekday", {
                weekday: weekdayLabel(day, language, "long"),
              }),
            )
          }
          fill={() =>
            fill(day === today ? "" : rangePrefill("9", "17", language))
          }
          busy={busy}
        />
      ) : (
        <div ref={list} className="space-y-1">
          {rows.map((row) => {
            if (row.kind === "suggestion")
              return (
                <SuggestionRow
                  key={`s-${row.item.fingerprint}`}
                  item={row.item}
                  time={`${at(row.start)}–${at(row.end)}`}
                  busy={busy}
                  accept={() => accept([row.item])}
                  dismiss={() =>
                    void write(
                      "time.suggestion_dismiss",
                      { date: day, fingerprint: row.item.fingerprint },
                      t("webTime.suggestionDismissed"),
                    ).catch((error) => toast.error(errorText(error)))
                  }
                />
              );
            if (row.kind === "gap")
              return (
                <div
                  key={`gap-${row.start}`}
                  className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-card border border-dashed border-line px-3 py-2 text-meta text-text-2"
                >
                  <span className="w-[92px] shrink-0 font-mono text-[12.5px] tabular-nums">
                    {at(row.start)}–{at(row.end)}
                  </span>
                  <span className="flex-1">
                    {t("webTime.luecke")}{" "}
                    {duration((row.end - row.start) / 1000)}
                  </span>
                  <span className="flex gap-1">
                    {row.before && (
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={busy}
                        title={t("webTime.wieDavor", {
                          entryLabel: entryLabel(row.before, language),
                        })}
                        onClick={() => {
                          const before = row.before as Entry;
                          void write(
                            "time.add",
                            {
                              project: before.project?.slug ?? null,
                              task: before.task?.num ?? null,
                              description: before.description,
                              billable: before.billable,
                              start: new Date(row.start).toISOString(),
                              end: new Date(row.end).toISOString(),
                            },
                            t("webTime.gapFilled"),
                          ).catch((error) => toast.error(errorText(error)));
                        }}
                      >
                        {t("webTime.wieDavor2")}
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() =>
                        fill(rangePrefill(at(row.start), at(row.end), language))
                      }
                    >
                      {t("webTime.fuellen")}
                    </Button>
                  </span>
                </div>
              );
            const { entry } = row;
            index += 1;
            const position = index;
            const frozen = lock(entry);
            if (editing === entry.id)
              return (
                <RowEditor
                  key={entry.id}
                  entry={entry}
                  close={() => {
                    setEditing(undefined);
                    requestAnimationFrame(() => focusRow(position));
                  }}
                />
              );
            const running = !entry.endedAt;
            return (
              <EntryRow
                key={entry.id}
                entry={entry}
                time={`${at(row.start)}–${running && row.end === now ? t("webTime.now") : at(row.end)}`}
                seconds={(row.end - row.start) / 1000}
                since={
                  Date.parse(entry.startedAt) < dayStart
                    ? t("webTime.sinceDateTime", {
                        day:
                          localDate(entry.startedAt, zone) === plusDays(day, -1)
                            ? t("webTime.yesterdayLowercase")
                            : weekdayLabel(
                                localDate(entry.startedAt, zone),
                                language,
                              ),
                        time: clockTime(entry.startedAt, zone),
                      })
                    : undefined
                }
                selected={selected.has(entry.id)}
                choosing={choosing || selected.size > 0}
                note={frozen.label}
                onKeyDown={(event) => rowKeys(event, entry, position)}
                onOpen={() => !frozen.frozen && setEditing(entry.id)}
                onToggle={() => toggle(entry.id)}
                menu={
                  <Menu
                    label={t("webTime.eintragaktionen")}
                    trigger={
                      <Button
                        size="sm"
                        square
                        variant="ghost"
                        aria-label={t("webTime.eintragaktionen")}
                        icon={<IconMore size={16} />}
                      />
                    }
                    items={[
                      {
                        label: t("webTime.fortsetzen"),
                        disabled: running,
                        onSelect: () => timer?.continueEntry(entry.id),
                      },
                      {
                        label: t("webTime.bearbeiten"),
                        disabled: frozen.frozen,
                        onSelect: () => setEditing(entry.id),
                      },
                      {
                        label: t("webTime.teilen"),
                        disabled: frozen.frozen || running,
                        onSelect: () => setSplit(entry),
                      },
                      {
                        label: t("webTime.anheften"),
                        onSelect: () => pin({ from: entry.id }),
                      },
                      {
                        label: t("webTime.aufAnderenTagKopieren"),
                        disabled: running,
                        // The line takes it from here: add "gestern", "Montag" or "3.12." and Enter.
                        onSelect: () => timer?.openLine(phraseOf(entry)),
                      },
                      {
                        label: t("webTime.loeschen"),
                        disabled: frozen.frozen,
                        onSelect: () =>
                          void write(
                            "time.delete",
                            { id: entry.id },
                            t("webTime.zeitGeloescht"),
                          ).catch((error) => toast.error(errorText(error))),
                      },
                    ]}
                  />
                }
              />
            );
          })}
        </div>
      )}
      {selected.size > 0 && (
        <BulkBar
          ids={[...selected]}
          clear={() => {
            setSelected(new Set());
            setChoosing(false);
          }}
        />
      )}
      <Dialog
        open={Boolean(split)}
        onOpenChange={(open) => !open && setSplit(undefined)}
        title={t("webTime.zeiteintragTeilen")}
      >
        {split && <Split entry={split} close={() => setSplit(undefined)} />}
      </Dialog>
    </section>
  );
}

function EntryRow({
  entry,
  time,
  seconds,
  since,
  selected,
  choosing,
  note,
  menu,
  onOpen,
  onToggle,
  onKeyDown,
}: {
  entry: Entry;
  time: string;
  seconds: number;
  since?: string;
  selected: boolean;
  choosing: boolean;
  note: string | null;
  menu: ReactNode;
  onOpen: () => void;
  onToggle: () => void;
  onKeyDown: (event: KeyboardEvent<HTMLElement>) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const projects = useProjects();
  const timer = useTimer();
  const running = !entry.endedAt;
  const label = entryLabel(entry, language);
  const project = entry.project?.name ?? t("webTime.ohneProjekt");
  return (
    <article
      data-row
      data-entry={entry.id}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: rows are walked with j/k like every list here.
      tabIndex={0}
      // The row keys are checked where DayList passes them in.
      onKeyDown={(event) => onKeyDown(event)}
      aria-label={`${time}, ${label}, ${duration(entry.seconds)}`}
      className={cx(
        "group flex min-h-12 items-center gap-3 rounded-card px-3 py-2 outline-none focus-visible:glass-lit",
        selected ? "glass-lit" : "hover-fine:bg-fill-1",
      )}
    >
      <label
        className={cx(
          "-ml-1 flex size-8 shrink-0 cursor-pointer items-center justify-center",
          !choosing && !selected && "hidden hover-fine:group-hover:flex",
        )}
      >
        <span className="sr-only">{t("webTime.auswaehlen")}</span>
        <input type="checkbox" checked={selected} onChange={onToggle} />
      </label>
      <span className="w-[92px] shrink-0 font-mono text-[12.5px] tabular-nums text-text-2 max-sm:hidden">
        {time}
      </span>
      <button
        type="button"
        onClick={choosing ? onToggle : onOpen}
        className="min-w-0 flex-1 text-left"
      >
        <span className="flex items-center gap-2">
          <Bead
            hue={entry.project ? projects.hue(entry.project.slug) : undefined}
          />
          <span className="truncate text-body font-medium">{label}</span>
        </span>
        <span className="mt-0.5 flex flex-wrap gap-x-2 pl-[18px] text-meta text-text-2">
          <span className="font-mono text-[12px] tabular-nums sm:hidden">
            {time}
          </span>
          {label !== project && <span className="truncate">{project}</span>}
          {entry.task && label !== entry.task.title && (
            <span className="truncate text-text-3">{entry.task.title}</span>
          )}
          {!entry.billable && entry.project && (
            <span className="text-text-3">{t("webTime.intern")}</span>
          )}
          {since && <span className="text-text-3">{since}</span>}
          {entry.seconds > 10 * 3600 && entry.endedAt && (
            <span className="text-bernstein">
              {t("webTime.stdAmStueckStimmt", {
                duration: duration(entry.seconds),
              })}
            </span>
          )}
          {note && <span className="text-text-3">{note}</span>}
        </span>
      </button>
      <span
        className={cx(
          "shrink-0 font-mono text-body tabular-nums",
          running ? "text-strom" : "text-text",
        )}
      >
        {running && timer?.clock && !since ? (
          <LiveDigits startedAt={entry.startedAt} clock={timer.clock} />
        ) : (
          duration(seconds)
        )}
      </span>
      <span className="shrink-0">{menu}</span>
    </article>
  );
}

function EmptyDay({
  day,
  today,
  workday,
  off,
  away,
  lastWeek,
  copy,
  fill,
  busy,
}: {
  day: string;
  today: string;
  workday: boolean;
  off: string | null;
  away: () => void;
  lastWeek: Entry[];
  copy: () => void;
  fill: () => void;
  busy: boolean;
}) {
  const language = useLanguage();
  const t = useT();
  const quiet = "px-1 py-4 text-meta text-text-2";
  if (off) return <p className={quiet}>{off}.</p>;
  if (!workday) return <p className={quiet}>{t("webTime.frei")}</p>;
  if (day > today)
    return (
      <p className={quiet}>
        {t("webTime.nochNicht")}{" "}
        <button
          type="button"
          className="text-text underline-offset-2 hover-fine:underline"
          onClick={away}
        >
          {t("webTime.urlaubEintragen")}
        </button>
      </p>
    );
  if (day === today)
    return <p className={quiet}>{t("webTime.nochNichtsHeuteTippen")}</p>;
  const sum = lastWeek.reduce((total, entry) => total + entry.seconds, 0);
  return (
    <div className="rounded-panel border border-dashed border-line-strong p-4 sm:p-5">
      <p className="text-body">{t("webTime.nichtsErfasst")}</p>
      <div className="mt-3 flex flex-wrap gap-2">
        {lastWeek.length > 0 && (
          <Button variant="secondary" disabled={busy} onClick={copy}>
            {t("webTime.wieLetztenStd", {
              value: weekdayLabel(day, language, "long"),
              duration: duration(sum),
            })}
          </Button>
        )}
        <Button variant="ghost" onClick={fill}>
          {t("webTime.selbstEintragen")}
        </Button>
        <Button variant="ghost" onClick={away}>
          {t("webTime.urlaubOderKrank")}
        </Button>
      </div>
      {lastWeek.length > 0 && (
        <p className="mt-2 text-meta text-text-3">
          {[...new Set(lastWeek.map((entry) => entryLabel(entry, language)))]
            .slice(0, 4)
            .join(", ")}
        </p>
      )}
    </div>
  );
}

/** A dashed row: something Zack saw, not yet time. One click makes it time. */
function SuggestionRow({
  item,
  time,
  busy,
  accept,
  dismiss,
}: {
  item: Suggestion;
  time: string;
  busy: boolean;
  accept: () => void;
  dismiss: () => void;
}) {
  const t = useT();
  const projects = useProjects();
  const usable = Boolean(item.project || item.task);
  return (
    <div className="flex min-h-12 items-center gap-3 rounded-card border border-dashed border-line-strong px-3 py-2">
      <span className="w-[92px] shrink-0 font-mono text-[12.5px] tabular-nums text-text-3 max-sm:hidden">
        {time}
      </span>
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-2">
          <Bead
            hue={item.project ? projects.hue(item.project.slug) : undefined}
          />
          <span className="truncate text-body text-text-2">
            {item.description}
          </span>
        </span>
        <span className="mt-0.5 block truncate pl-[18px] text-meta text-text-3">
          <span className="font-mono sm:hidden">{time} · </span>
          {item.evidence}
        </span>
      </span>
      <span className="shrink-0 font-mono text-body tabular-nums text-text-3">
        {duration(item.seconds)}
      </span>
      <Button
        size="sm"
        variant="secondary"
        disabled={busy || !usable}
        title={usable ? undefined : t("webTime.ohneProjektErstBearbeiten")}
        onClick={accept}
      >
        {t("webTime.uebernehmen")}
      </Button>
      <Button
        size="sm"
        square
        variant="ghost"
        aria-label={t("webTime.vorschlagVerwerfen")}
        disabled={busy}
        icon={<IconClose size={14} />}
        onClick={dismiss}
      />
    </div>
  );
}

function RowEditor({ entry, close }: { entry: Entry; close: () => void }) {
  const language = useLanguage();
  const t = useT();
  const { zone } = useTimeSettings();
  const { write, busy } = useTimeWrite();
  const id = useId();
  const running = !entry.endedAt;
  const [description, setDescription] = useState(entry.description);
  const [choice, setChoice] = useState<Choice | undefined>(() =>
    entry.task
      ? {
          task: entry.task.num,
          project: entry.project?.slug,
          label: entry.task.title,
        }
      : entry.project
        ? { project: entry.project.slug, label: entry.project.name }
        : undefined,
  );
  const [from, setFrom] = useState(clockTime(entry.startedAt, zone));
  const [to, setTo] = useState(
    entry.endedAt ? clockTime(entry.endedAt, zone) : "",
  );
  const [billable, setBillable] = useState(entry.billable);
  const [message, setMessage] = useState("");
  async function save() {
    setMessage("");
    try {
      const patch: OpInput<"time.update"> = { id: entry.id };
      if (description !== entry.description) patch.description = description;
      const project = choice?.project ?? null;
      const task = choice?.task ?? null;
      if (project !== (entry.project?.slug ?? null)) patch.project = project;
      if (task !== (entry.task?.num ?? null) || patch.project !== undefined)
        patch.task = task;
      if (billable !== entry.billable) patch.billable = billable;
      if (from !== clockTime(entry.startedAt, zone))
        patch.start = dateTime(
          `${localDate(entry.startedAt, zone)}T${from}`,
          zone,
          { language },
        );
      // Von and bis are read on the entry's own day; an earlier bis means overnight.
      const first = localDate(entry.startedAt, zone);
      if (entry.endedAt && to !== clockTime(entry.endedAt, zone))
        patch.end = dateTime(
          `${to <= from ? plusDays(first, 1) : first}T${to}`,
          zone,
          { language },
        );
      if (Object.keys(patch).length > 1)
        await write("time.update", patch, t("webTime.zeitGeaendert"));
      close();
    } catch (error) {
      setMessage(errorText(error));
    }
  }
  return (
    <form
      className="glass-tile space-y-3 rounded-panel border border-line p-3.5 sm:p-4"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          close();
        }
      }}
    >
      <Input
        aria-label={t("webTime.wasHastDuGemacht")}
        autoFocus
        value={description}
        placeholder={entry.task?.title ?? t("webTime.wasHastDuGemacht")}
        maxLength={fieldLimits.timeDescription}
        onChange={(event) => setDescription(event.target.value)}
      />
      <TaskChoice
        value={choice}
        onChange={setChoice}
        label={t("webTime.aufgabeOderProjekt")}
      />
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor={`${id}-from`} className="text-meta text-text-2">
          {t("webTime.von")}
        </label>
        <Input
          id={`${id}-from`}
          type="time"
          value={from}
          onChange={(event) => setFrom(event.target.value)}
          className="!w-[112px] font-mono"
        />
        {!running && (
          <>
            <label htmlFor={`${id}-to`} className="text-meta text-text-2">
              {t("webTime.bis2")}
            </label>
            <Input
              id={`${id}-to`}
              type="time"
              value={to}
              onChange={(event) => setTo(event.target.value)}
              className="!w-[112px] font-mono"
            />
          </>
        )}
        <label className="time-toggle ml-auto">
          <input
            type="checkbox"
            checked={billable}
            onChange={(event) => setBillable(event.target.checked)}
          />{" "}
          {t("webTime.abrechenbar")}
        </label>
      </div>
      <FieldMessage>{message}</FieldMessage>
      <div className="flex justify-end gap-1.5">
        <Button variant="ghost" onClick={close}>
          {t("webTime.abbrechen")}
        </Button>
        <Button type="submit" variant="secondary" disabled={busy}>
          {t("settings.save")}
        </Button>
      </div>
    </form>
  );
}

/** Several entries at once: project, billable or gone, as one undoable step. */
function BulkBar({ ids, clear }: { ids: string[]; clear: () => void }) {
  const t = useT();
  const projects = useProjects();
  const { write, busy } = useTimeWrite();
  // One server step each, so one undo brings the whole selection back.
  const update = (
    patch: Omit<OpInput<"time.bulk_update">, "ids">,
    label: string,
  ) =>
    void write("time.bulk_update", { ids, ...patch }, label)
      .then(clear)
      .catch((error) => toast.error(errorText(error)));
  return (
    <div
      role="toolbar"
      aria-label={t("webTime.auswahl")}
      className="glass-float rim fixed left-1/2 z-30 flex max-w-[calc(100vw-24px)] -translate-x-1/2 items-center gap-1 overflow-x-auto rounded-full px-2 py-1.5 md:bottom-6 max-md:[bottom:calc(var(--dock)+52px)]"
    >
      <span className="shrink-0 px-2 text-meta font-semibold">
        {t("webTime.ausgewaehlt", { length: ids.length })}
      </span>
      <select
        aria-label={t("webTime.projektFuerDieAuswahl")}
        className="select-capsule h-9 shrink-0"
        value=""
        disabled={busy}
        onChange={(event) =>
          update(
            { project: event.target.value || null, task: null },
            t("webTime.projectChanged"),
          )
        }
      >
        <option value="">{t("webTime.projekt2")}</option>
        {projects.list.map((project) => (
          <option key={project.id} value={project.slug}>
            {project.name}
          </option>
        ))}
      </select>
      {[true, false].map((billable) => (
        <Button
          key={String(billable)}
          size="sm"
          variant="ghost"
          disabled={busy}
          onClick={() =>
            update(
              { billable },
              billable ? t("webTime.setBillable") : t("webTime.setInternal"),
            )
          }
        >
          {billable ? t("webTime.abrechenbar") : t("webTime.intern2")}
        </Button>
      ))}
      <Button
        size="sm"
        variant="ghost"
        disabled={busy}
        onClick={() =>
          void write(
            "time.bulk_delete",
            { ids },
            t("webTime.entriesDeleted", { count: ids.length }),
          )
            .then(clear)
            .catch((error) => toast.error(errorText(error)))
        }
      >
        {t("webTime.loeschen")}
      </Button>
      <Button size="sm" variant="ghost" onClick={clear}>
        {t("settings.areasDone")}
      </Button>
    </div>
  );
}
