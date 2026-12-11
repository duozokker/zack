import type { OpInput } from "@zack/core";
import { fieldLimits } from "@zack/core/text-limits";
import { type FormEvent, useId, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText } from "../lib/api";
import { useProjects } from "../shell/data";
import { Button } from "../ui/Button";
import { FieldMessage, field, Input } from "../ui/Input";
import { useTimeSettings, useTimeWrite } from "./actions";
import {
  dateTime,
  durationInput,
  type Entry,
  localDate,
  localInput,
  plusDays,
} from "./model";
import { type Choice, TaskChoice } from "./TaskChoice";

export type EntrySeed = {
  project?: string;
  task?: number;
  taskTitle?: string;
  date?: string;
  start?: string;
  end?: string;
  startInstant?: string;
  endInstant?: string;
  description?: string;
  actor?: string;
  billable?: boolean;
  duration?: string;
};

export function EntryForm({
  seed,
  entry,
  onDone,
  onCancel,
}: {
  seed?: EntrySeed;
  entry?: Entry;
  onDone: () => void;
  onCancel?: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const { config, zone } = useTimeSettings();
  const projects = useProjects();
  const id = useId();
  const initialDay = entry
    ? localDate(entry.startedAt, zone)
    : (seed?.date ?? localDate(new Date(), zone));
  const [day, setDay] = useState(initialDay);
  const [mode, setMode] = useState<"duration" | "interval">(
    entry || seed?.start ? "interval" : "duration",
  );
  const [start, setStart] = useState(
    entry
      ? localInput(entry.startedAt, zone)
      : (seed?.start ?? `${initialDay}T09:00`),
  );
  const [end, setEnd] = useState(
    entry?.endedAt
      ? localInput(entry.endedAt, zone)
      : (seed?.end ?? `${initialDay}T10:00`),
  );
  const [length, setLength] = useState(seed?.duration ?? "");
  const [project, setProject] = useState(
    entry?.project?.slug ?? seed?.project ?? "",
  );
  const [task, setTask] = useState<Choice | undefined>(() => {
    const num = entry?.task?.num ?? seed?.task;
    return num
      ? {
          task: num,
          project: entry?.project?.slug ?? seed?.project,
          label: entry?.task?.title ?? seed?.taskTitle ?? `Z-${num}`,
        }
      : undefined;
  });
  const [description, setDescription] = useState(
    entry?.description ?? seed?.description ?? "",
  );
  const [billable, setBillable] = useState<boolean | undefined>(
    entry?.billable ?? seed?.billable,
  );
  const [initial] = useState(() => ({
    start,
    end,
    project,
    task: task?.task ?? null,
    description,
    billable,
    startInstant: entry?.startedAt ?? seed?.startInstant,
    endInstant: entry?.endedAt ?? seed?.endInstant,
  }));
  const [message, setMessage] = useState("");
  const { write, busy } = useTimeWrite();
  const effectiveBillable =
    billable ?? projects.bySlug.get(project)?.billable ?? false;
  const running = Boolean(entry && !entry.endedAt);

  async function submit(event: FormEvent) {
    event.preventDefault();
    setMessage("");
    try {
      const timing: Pick<
        OpInput<"time.add">,
        "start" | "end" | "date" | "duration"
      > = mode === "interval"
        ? {
            start:
              start === initial.start && initial.startInstant
                ? initial.startInstant
                : dateTime(start, zone, { language }),
            ...(!running
              ? {
                  end:
                    end === initial.end && initial.endInstant
                      ? initial.endInstant
                      : dateTime(end, zone, { language }),
                }
              : {}),
          }
        : { date: day, duration: durationInput(length) };
      const fields = {
        project: project || null,
        task: task?.task ?? null,
        description,
        billable: effectiveBillable,
      };
      if (entry) {
        const patch: OpInput<"time.update"> = { id: entry.id };
        if (project !== initial.project) patch.project = fields.project;
        if (fields.task !== initial.task || project !== initial.project)
          patch.task = fields.task;
        if (description !== initial.description)
          patch.description = description;
        if (
          billable !== undefined &&
          (billable !== initial.billable || project !== initial.project)
        )
          patch.billable = billable;
        if (start !== initial.start) patch.start = timing.start;
        if (end !== initial.end && timing.end) patch.end = timing.end;
        // The server checks the interval against the other current endpoint.
        if (Object.keys(patch).length > 1)
          await write("time.update", patch, t("webTime.zeitGeaendert"));
      } else {
        if (
          timing.start &&
          timing.end &&
          Date.parse(timing.end) <= Date.parse(timing.start)
        )
          throw new Error(t("webTime.endAfterStart"));
        await write(
          "time.add",
          {
            ...fields,
            ...timing,
            actor: seed?.actor,
          },
          t("webTime.zeitErfasst"),
        );
      }
      onDone();
    } catch (error) {
      setMessage(errorText(error));
    }
  }
  return (
    <form className="space-y-3.5" onSubmit={(event) => void submit(event)}>
      {!entry && (
        <div className="flex gap-1">
          <Button
            size="sm"
            variant={mode === "duration" ? "secondary" : "ghost"}
            onClick={() => setMode("duration")}
          >
            {t("webTime.dauer")}
          </Button>
          <Button
            size="sm"
            variant={mode === "interval" ? "secondary" : "ghost"}
            onClick={() => setMode("interval")}
          >
            {t("webTime.vonBis")}
          </Button>
        </div>
      )}
      <div className="grid grid-cols-2 gap-3 max-[420px]:grid-cols-1">
        {mode === "duration" ? (
          <>
            <label className="time-field" htmlFor={`${id}-date`}>
              {t("webTime.datum")}
              <Input
                id={`${id}-date`}
                type="date"
                required
                value={day}
                onChange={(event) => setDay(event.target.value)}
              />
            </label>
            <label className="time-field" htmlFor={`${id}-duration`}>
              {t("webTime.dauer")}
              <Input
                id={`${id}-duration`}
                required
                placeholder={t("webTime.text130Oder90m")}
                value={length}
                onChange={(event) => setLength(event.target.value)}
              />
            </label>
          </>
        ) : (
          <>
            <label className="time-field" htmlFor={`${id}-start`}>
              {t("webTime.von")}
              <Input
                id={`${id}-start`}
                type="datetime-local"
                required
                value={start}
                onChange={(event) => {
                  const value = event.target.value;
                  setStart(value);
                  if (!entry && value >= end)
                    setEnd(`${plusDays(value.slice(0, 10), 0)}T23:59`);
                }}
              />
            </label>
            {!running && (
              <label className="time-field" htmlFor={`${id}-end`}>
                {t("webTime.bis")}
                <Input
                  id={`${id}-end`}
                  type="datetime-local"
                  required
                  value={end}
                  onChange={(event) => setEnd(event.target.value)}
                />
              </label>
            )}
          </>
        )}
        <label className="time-field">
          {t("labels.fieldProject")}
          <select
            className={`${field} h-11`}
            required={config?.requireProject}
            value={project}
            onChange={(event) => {
              setProject(event.target.value);
              setTask(undefined);
              setBillable(undefined);
            }}
          >
            <option value="">{t("webTime.projektWaehlen")}</option>
            {entry?.project && !projects.bySlug.has(entry.project.slug) && (
              <option value={entry.project.slug}>{entry.project.name}</option>
            )}
            {projects.list.map((item) => (
              <option key={item.id} value={item.slug}>
                {item.name}
              </option>
            ))}
          </select>
        </label>
        <div className="time-field">
          <span>{t("webTime.aufgabe")}</span>
          <TaskChoice
            value={task}
            project={project || undefined}
            label={t("webTime.aufgabeSuchen")}
            onChange={(choice) => {
              setTask(choice);
              if (choice?.project && choice.project !== project) {
                setProject(choice.project);
                setBillable(undefined);
              }
            }}
          />
        </div>
      </div>
      <label className="time-field" htmlFor={`${id}-description`}>
        {t("errors.fieldTimelineBody")}
        <Input
          id={`${id}-description`}
          value={description}
          placeholder={t("webTime.wasHastDuGemacht")}
          required={config?.requireDescription && !running}
          maxLength={fieldLimits.timeDescription}
          onChange={(event) => setDescription(event.target.value)}
        />
      </label>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <label className="time-toggle">
          <input
            type="checkbox"
            checked={effectiveBillable}
            onChange={(event) => setBillable(event.target.checked)}
          />{" "}
          {t("webTime.abrechenbar")}
        </label>
        <div className="flex flex-wrap gap-1">
          {onCancel && (
            <Button variant="ghost" onClick={onCancel}>
              {t("webTime.abbrechen")}
            </Button>
          )}
          <Button type="submit" variant="primary" disabled={busy}>
            {entry ? t("settings.save") : t("webTime.zeitErfassen")}
          </Button>
        </div>
      </div>
      <FieldMessage>{message}</FieldMessage>
    </form>
  );
}
