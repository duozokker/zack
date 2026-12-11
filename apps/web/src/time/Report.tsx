import { useQuery } from "@tanstack/react-query";
import type { OpInput, OpOutput } from "@zack/core";
import { type CSSProperties, type ReactNode, useId, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useActors, useMe, useProjects } from "../shell/data";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, field, Input } from "../ui/Input";
import { IconDownload } from "../ui/icons";
import { Menu } from "../ui/Menu";
import { toast } from "../ui/Toast";
import { useTimeSettings, useTimeWrite } from "./actions";
import { EntryLine } from "./Day";
import {
  dateTime,
  dayLabel,
  decimal,
  duration,
  freezeReason,
  monday,
  money,
  plusDays,
  type Range,
} from "./model";
import { type Choice, TaskChoice } from "./TaskChoice";
import { Quiet, TimeSection } from "./ui";

type ReportInput = OpInput<"time.report">;
type Dimension = Extract<ReportInput["groupBy"], string>;
type ReportRow = OpOutput<"time.report">["rows"][number];
const dimensions: Record<Dimension, PlainKey> = {
  client: "webTime.kunde",
  project: "labels.fieldProject",
  person: "webTime.person",
  task: "webTime.aufgabe",
  day: "webTime.tag",
  week: "webTime.woche",
  month: "webTime.month",
  tag: "webTime.tagLabel",
  billable: "webTime.abrechenbar",
  description: "errors.fieldTimelineBody",
};
const groupOptions = Object.keys(dimensions) as Dimension[];
const seriesColors = [
  "var(--color-strom)",
  "var(--color-minze)",
  "var(--color-bernstein)",
  "var(--color-silber)",
  "var(--color-text-3)",
];
const presets = {
  open: "webTime.allesBisHeute",
  week: "webTime.dieseWoche",
  lastWeek: "webTime.letzteWoche",
  month: "webTime.dieserMonat",
  lastMonth: "webTime.letzterMonat",
  custom: "webTime.freierZeitraum",
} as const;
type Preset = keyof typeof presets;
function presetRange(preset: Preset, today: string): Range {
  const startOfWeek = monday(today);
  const startOfMonth = `${today.slice(0, 7)}-01`;
  switch (preset) {
    case "open":
      return { from: "2000-01-01", to: today };
    case "lastWeek":
      return { from: plusDays(startOfWeek, -7), to: plusDays(startOfWeek, -1) };
    case "month":
      return { from: startOfMonth, to: today };
    case "lastMonth": {
      const last = plusDays(startOfMonth, -1);
      return { from: `${last.slice(0, 7)}-01`, to: last };
    }
    default:
      return { from: startOfWeek, to: plusDays(startOfWeek, 6) };
  }
}
export function useRange(today: string, initial: Preset = "week") {
  const [preset, setPreset] = useState<Preset>(initial);
  const [custom, setCustom] = useState<Range>(() =>
    presetRange(initial, today),
  );
  const range = preset === "custom" ? custom : presetRange(preset, today);
  return {
    preset,
    setPreset,
    range,
    setCustom,
    valid: Boolean(range.from && range.to && range.from <= range.to),
  };
}
export function RangePicker({ model }: { model: ReturnType<typeof useRange> }) {
  const language = useLanguage();
  const t = useT();
  const id = useId();
  return (
    <div className="flex flex-wrap items-end gap-2">
      <label htmlFor={id} className="time-field">
        {t("webTime.zeitraum")}
        <select
          id={id}
          className={`${field} h-11 min-w-40`}
          value={model.preset}
          onChange={(event) => {
            if (event.target.value === "custom") model.setCustom(model.range);
            model.setPreset(event.target.value as Preset);
          }}
        >
          {(Object.keys(presets) as Preset[]).map((preset) => (
            <option key={preset} value={preset}>
              {t(presets[preset])}
            </option>
          ))}
        </select>
      </label>
      {model.preset === "custom" && (
        <>
          <label htmlFor={`${id}-from`} className="time-field">
            {t("webTime.von")}
            <Input
              id={`${id}-from`}
              type="date"
              value={model.range.from}
              onChange={(event) =>
                model.setCustom({ ...model.range, from: event.target.value })
              }
            />
          </label>
          <label htmlFor={`${id}-to`} className="time-field">
            {t("webTime.bis")}
            <Input
              id={`${id}-to`}
              type="date"
              value={model.range.to}
              onChange={(event) =>
                model.setCustom({ ...model.range, to: event.target.value })
              }
            />
          </label>
        </>
      )}
      {model.preset !== "custom" && (
        <span className="pb-2.5 text-meta text-text-3">
          {dayLabel(model.range.from, undefined, language)} –{" "}
          {dayLabel(model.range.to, undefined, language)}
        </span>
      )}
    </div>
  );
}

export function ChoiceField({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: [string, ReactNode][];
  onChange: (value: string) => void;
}) {
  const id = useId();
  return (
    <label htmlFor={id} className="time-field">
      {label}
      <select
        id={id}
        className={`${field} h-11 truncate`}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      >
        {options.map(([key, text]) => (
          <option key={key} value={key}>
            {text}
          </option>
        ))}
      </select>
    </label>
  );
}
export function useDownload() {
  const { write, busy } = useTimeWrite();
  const prepare = async (input: OpInput<"time.export">) => {
    try {
      const result = await write("time.export", input);
      if (result) {
        const link = document.createElement("a");
        link.href = result.path;
        link.download = result.name;
        link.click();
      }
    } catch (error) {
      toast.error(errorText(error));
    }
  };
  return { prepare, busy };
}
type Drill = { row: ReportRow; path: ReportRow[] };
export function ReportView({ today }: { today: string }) {
  const t = useT();
  const me = useMe();
  const { humans } = useActors();
  const projects = useProjects();
  const clients =
    useQuery(opQuery("client.list", { archived: true })).data ?? [];
  const range = useRange(today);
  const [groups, setGroups] = useState<Dimension[]>(["project", "person"]);
  const [showFilters, setShowFilters] = useState(false);
  const [person, setPerson] = useState("");
  const [project, setProject] = useState("");
  const [client, setClient] = useState("");
  const [task, setTask] = useState<Choice>();
  const [billable, setBillable] = useState("");
  const [invoiced, setInvoiced] = useState("");
  const [drill, setDrill] = useState<Drill>();
  const download = useDownload();
  const filters = {
    actors: person ? [person] : undefined,
    projects: project ? [project] : undefined,
    clients: client ? [client] : undefined,
    tasks: task?.task ? [task.task] : undefined,
    billable: billable ? billable === "yes" : undefined,
    invoiced: invoiced ? invoiced === "yes" : undefined,
  };
  const args = {
    ...range.range,
    ...filters,
    groupBy: groups,
    finishedOnly: true,
  };
  const report = useQuery({
    ...opQuery("time.report", args),
    enabled: range.valid,
  });
  const chartGroup: Dimension[] =
    groups[0] === "day" ? ["day"] : ["day", groups[0]];
  const chart = useQuery({
    ...opQuery("time.report", { ...args, groupBy: chartGroup }),
    enabled: range.valid,
  });
  const moneyShown = me.role === "owner";
  const filterCount = [
    person,
    project,
    client,
    task?.task,
    billable,
    invoiced,
  ].filter(Boolean).length;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-2">
        <RangePicker model={range} />
        <div className="flex flex-wrap gap-1">
          <Button
            size="sm"
            variant="ghost"
            aria-expanded={showFilters}
            onClick={() => setShowFilters((value) => !value)}
          >
            {t("webTime.filter")}
            {filterCount ? ` (${filterCount})` : ""}
          </Button>
          <Menu
            label={t("webTime.auswertungExportieren")}
            trigger={
              <Button
                variant="primary"
                icon={<IconDownload size={16} />}
                disabled={!range.valid || download.busy}
              >
                {t("webTime.export")}
              </Button>
            }
            items={(
              [
                ["csv", "CSV"],
                ["xlsx", "Excel"],
                ["pdf", "PDF"],
              ] as const
            ).map(([format, label]) => ({
              label,
              onSelect: () =>
                void download.prepare({
                  ...range.range,
                  ...filters,
                  groupBy: groups,
                  kind: "summary",
                  format,
                  showAmounts: moneyShown,
                }),
            }))}
          />
        </div>
      </div>
      {showFilters && (
        <TimeSection title={t("webTime.filter")}>
          <div className="grid gap-3 sm:grid-cols-3">
            <ChoiceField
              label={t("webTime.person")}
              value={person}
              onChange={setPerson}
              options={[
                ["", t("webTime.allPeople")],
                ...humans.map((item): [string, string] => [
                  item.handle,
                  item.signedIn
                    ? item.name
                    : `${item.name} ${t("webTime.notSignedInSuffix")}`,
                ]),
              ]}
            />
            <ChoiceField
              label={t("labels.fieldProject")}
              value={project}
              onChange={setProject}
              options={[
                ["", t("webTime.allProjects")],
                ...projects.list.map((item): [string, string] => [
                  item.slug,
                  item.name,
                ]),
              ]}
            />
            <ChoiceField
              label={t("webTime.kunde")}
              value={client}
              onChange={setClient}
              options={[
                ["", t("webTime.allClients")],
                ...clients.map((item): [string, string] => [
                  item.id,
                  item.name,
                ]),
              ]}
            />
            <div className="time-field">
              <span>{t("webTime.aufgabe")}</span>
              <TaskChoice
                value={task}
                label={t("webTime.alleAufgaben")}
                onChange={setTask}
              />
            </div>
            <ChoiceField
              label={t("webTime.abrechenbar")}
              value={billable}
              onChange={setBillable}
              options={[
                ["", t("nav.all")],
                ["yes", t("webTime.abrechenbar")],
                ["no", t("webTime.nonBillable")],
              ]}
            />
            <ChoiceField
              label={t("webTime.rechnungsstatus")}
              value={invoiced}
              onChange={setInvoiced}
              options={[
                ["", t("nav.all")],
                ["yes", t("webTime.invoiced")],
                ["no", t("webTime.offen")],
              ]}
            />
          </div>
        </TimeSection>
      )}
      {!range.valid && (
        <FieldMessage>{t("webTime.waehleEinEnddatumNach")}</FieldMessage>
      )}
      {report.isError && <FieldMessage>{errorText(report.error)}</FieldMessage>}
      {chart.data && (
        <TimeSection title={t("webTime.stundenProTag")}>
          <StackedChart rows={chart.data.rows} range={range.range} />
        </TimeSection>
      )}
      <TimeSection
        title={t("webTime.auswertung")}
        action={
          <div className="flex max-w-full flex-wrap gap-2">
            {[0, 1, 2].map((index) => (
              <ChoiceField
                key={index}
                label={t("webTime.ebene", { value: index + 1 })}
                value={groups[index] ?? ""}
                options={[
                  ...(index
                    ? [["", t("webTime.keine")] as [string, string]]
                    : []),
                  ...groupOptions
                    .filter(
                      (option) =>
                        option === groups[index] || !groups.includes(option),
                    )
                    .map((option): [string, string] => [
                      option,
                      t(dimensions[option]),
                    ]),
                ]}
                onChange={(value) => {
                  if (!value) return setGroups(groups.slice(0, index));
                  const next = [...groups];
                  next[Math.min(index, groups.length)] = value as Dimension;
                  setGroups(next);
                }}
              />
            ))}
          </div>
        }
      >
        {report.data && <ReportTable report={report.data} onDrill={setDrill} />}
        {!report.data && range.valid && !report.isError && (
          <Quiet>{t("webTime.auswertungWirdGeladen")}</Quiet>
        )}
      </TimeSection>
      <Dialog
        open={Boolean(drill)}
        onOpenChange={(open) => {
          if (!open) setDrill(undefined);
        }}
        title={
          drill
            ? t("webTime.eintraege", { label: drill.row.label })
            : t("webTime.eintraege2")
        }
        className="max-h-[80vh] overflow-y-auto"
      >
        {drill && <ReportDrill drill={drill} input={args} />}
      </Dialog>
    </div>
  );
}

function StackedChart({ rows, range }: { rows: ReportRow[]; range: Range }) {
  const language = useLanguage();
  const t = useT();
  if (!rows.length) return <Quiet>{t("webTime.fuerDiesenZeitraumIst")}</Quiet>;
  const byDay = new Map(rows.map((row) => [row.key, row]));
  const labels = [
    ...new Set(
      rows.flatMap((row) =>
        row.rows.length ? row.rows.map((item) => item.label) : [t("nav.time")],
      ),
    ),
  ];
  const colors = new Map(
    labels.map((label, index) => [
      label,
      seriesColors[index % seriesColors.length],
    ]),
  );
  const days = [];
  for (
    let day = range.from;
    day <= range.to && days.length < 62;
    day = plusDays(day, 1)
  )
    days.push(day);
  const chartDays =
    rows.length > 62 || days.at(-1) !== range.to
      ? rows.flatMap((row) => row.key ?? [])
      : days;
  const max = Math.max(...rows.map((row) => row.seconds), 3600);
  return (
    <div className="space-y-3">
      <div className="flex items-start gap-2">
        <div
          className="flex h-[114px] shrink-0 flex-col justify-between font-mono text-[11px] text-text-3"
          aria-hidden="true"
        >
          <span>{duration(max)}</span>
          <span>0:00</span>
        </div>
        <div className="min-w-0 flex-1 overflow-x-auto">
          <div
            className="grid gap-1 border-b border-line px-1"
            style={{
              gridTemplateColumns: `repeat(${chartDays.length}, minmax(${chartDays.length > 14 ? 20 : 32}px, 1fr))`,
            }}
          >
            {chartDays.map((day, index) => {
              const row = byDay.get(day);
              const segments = row?.rows.length
                ? row.rows
                : row
                  ? [{ ...row, label: t("nav.time") }]
                  : [];
              return (
                <div
                  key={day}
                  className="grid grid-rows-[114px_auto] items-end text-center"
                  role="img"
                  aria-label={t("webTime.stunden2", {
                    dayLabel: dayLabel(day, undefined, language),
                    duration: duration(row?.seconds),
                  })}
                >
                  <div className="mx-auto flex h-full w-[58%] max-w-12 flex-col-reverse justify-start overflow-hidden rounded-t-[5px]">
                    {segments.map((item) => (
                      <span
                        key={item.key ?? "unassigned"}
                        title={t("webTime.std7", {
                          label: item.label,
                          duration: duration(item.seconds),
                        })}
                        style={{
                          height: `${(100 * item.seconds) / max}%`,
                          backgroundColor: colors.get(item.label),
                        }}
                      />
                    ))}
                  </div>
                  <span className="min-h-6 pt-1 font-mono text-[10px] text-text-3">
                    {chartDays.length <= 14 || index % 4 === 0
                      ? day.slice(8)
                      : ""}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
      <ul className="flex flex-wrap gap-x-3 gap-y-1 text-[12px] text-text-2">
        {labels.map((label) => (
          <li key={label} className="flex items-center gap-1.5">
            <span
              className="size-2 rounded-full"
              style={{ backgroundColor: colors.get(label) }}
            />
            {label}
          </li>
        ))}
      </ul>
    </div>
  );
}

function ReportTable({
  report,
  onDrill,
}: {
  report: OpOutput<"time.report">;
  onDrill: (drill: Drill) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const [collapsed, setCollapsed] = useState<string[]>([]);
  const showMoney = report.totals.amountCents !== undefined;
  const billed = report.totals.roundedSeconds !== report.totals.seconds;
  const hours = (seconds: number) =>
    showMoney ? decimal(seconds, language) : duration(seconds);
  const cells = (row: typeof report.totals) => (
    <>
      <td>{hours(row.seconds)}</td>
      <td>{hours(row.billableSeconds)}</td>
      {billed && <td>{hours(row.roundedSeconds)}</td>}
      {showMoney && (
        <>
          <td>{money(row.amountCents ?? 0, row.currency, language)}</td>
          <td>{money(row.costCents ?? 0, row.currency, language)}</td>
        </>
      )}
    </>
  );
  const draw = (rows: ReportRow[], path: ReportRow[] = []): ReactNode =>
    rows.map((row) => {
      const next = [...path, row];
      const key = JSON.stringify(next.map((item) => item.key));
      const folded = collapsed.includes(key);
      return (
        <RowGroup key={key}>
          <tr className="border-t border-line">
            <th
              scope="row"
              className="text-left font-medium"
              style={{ "--depth": path.length } as CSSProperties}
            >
              <div className="flex items-center gap-1 pl-[calc(var(--depth)*12px)]">
                {row.rows.length > 0 ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    square
                    aria-expanded={!folded}
                    aria-label={
                      folded
                        ? t("webTime.untergruppenOeffnen")
                        : t("webTime.untergruppenSchliessen")
                    }
                    onClick={() =>
                      setCollapsed((state) =>
                        folded
                          ? state.filter((value) => value !== key)
                          : [...state, key],
                      )
                    }
                  >
                    {folded ? "+" : "−"}
                  </Button>
                ) : (
                  <span aria-hidden="true" className="w-8 shrink-0" />
                )}
                <button
                  type="button"
                  className="max-w-60 truncate text-left hover-fine:text-strom"
                  onClick={() => onDrill({ row, path: next })}
                >
                  {row.label}
                </button>
              </div>
            </th>
            {cells(row)}
          </tr>
          {!folded && draw(row.rows, next)}
        </RowGroup>
      );
    });
  return (
    <div className="overflow-x-auto">
      <table className="time-table min-w-[400px]">
        <thead>
          <tr>
            <th scope="col">{t("webTime.gruppe")}</th>
            <th scope="col">{t("nav.time")}</th>
            <th scope="col">{t("webTime.abrechenbar")}</th>
            {billed && <th scope="col">{t("webTime.gerundet")}</th>}
            {showMoney && (
              <>
                <th scope="col">{t("webTime.betrag")}</th>
                <th scope="col">{t("webTime.kosten")}</th>
              </>
            )}
          </tr>
        </thead>
        <tbody>{draw(report.rows)}</tbody>
        <tfoot>
          <tr className="border-t border-line font-semibold">
            <th scope="row">{t("webTime.gesamt")}</th>
            {cells(report.totals)}
          </tr>
        </tfoot>
      </table>
    </div>
  );
}
function RowGroup({ children }: { children: ReactNode }) {
  return <>{children}</>;
}

function ReportDrill({ drill, input }: { drill: Drill; input: ReportInput }) {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  const { zone, config } = useTimeSettings();
  const key = (dim: Dimension) =>
    drill.path.find((row) => row.groupBy === dim)?.key;
  const actor = key("person") ?? input.actors?.[0];
  const project = key("project") ?? input.projects?.[0];
  const client = key("client") ?? input.clients?.[0];
  const task =
    key("task") ?? (Array.isArray(input.tasks) ? input.tasks[0] : input.tasks);
  const day = key("day");
  const week = key("week");
  const month = key("month");
  const endOfMonth = month
    ? plusDays(
        `${new Date(Date.UTC(Number(month.slice(0, 4)), Number(month.slice(5, 7)), 1)).toISOString().slice(0, 10)}`,
        -1,
      )
    : undefined;
  const from =
    [input.from, day, week, month && `${month}-01`]
      .filter((bound): bound is string => Boolean(bound))
      .sort()
      .at(-1) ?? input.from;
  const to = [input.to, day, week && plusDays(week, 6), endOfMonth]
    .filter((bound): bound is string => Boolean(bound))
    .sort()[0];
  const clip = {
    start: Date.parse(dateTime(`${from}T00:00`, zone, { language })),
    end: Date.parse(dateTime(`${plusDays(to, 1)}T00:00`, zone, { language })),
  };
  const result = useQuery({
    ...opQuery("time.list", {
      from,
      to,
      actor: actor ?? "*",
      project,
      client,
      task,
      billable: key("billable") ? key("billable") === "true" : input.billable,
      invoiced: input.invoiced,
      finishedOnly: true,
      tag: key("tag") ?? undefined,
      limit: 500,
    }),
    enabled: from <= to,
  });
  const description = drill.path.find((row) => row.groupBy === "description");
  const rows =
    result.data?.entries.filter(
      (entry) =>
        entry.endedAt &&
        (description ? entry.description === (description.key ?? "") : true) &&
        (key("project") === null ? !entry.project : true) &&
        (key("client") === null ? !entry.client : true) &&
        (key("task") === null ? !entry.task : true) &&
        (key("tag") === null ? !entry.tags.length : true),
    ) ?? [];
  return (
    <div className="p-5">
      <p className="mb-2 text-meta text-text-3">
        {t("webTime.std6", { decimal: decimal(drill.row.seconds, language) })}
      </p>
      {result.isError && <FieldMessage>{errorText(result.error)}</FieldMessage>}
      {!rows.length && !result.isPending && !result.isError && (
        <Quiet>{t("webTime.keineEintraegeGefunden")}</Quiet>
      )}
      <div className="divide-y divide-line">
        {rows.map((entry) => (
          <EntryLine
            key={entry.id}
            entry={entry}
            canEdit={me.role === "owner" || entry.person.handle === me.handle}
            lock={freezeReason(entry, config, zone, undefined, language)}
            clip={clip}
          />
        ))}
      </div>
    </div>
  );
}
