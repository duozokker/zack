import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { type Language, type Translate, useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { inputLimit } from "../lib/limits";
import { useAreaOn } from "../shell/areas";
import { useActors, useMe, useProjects } from "../shell/data";
import { statusKey } from "../tasks/labels";
import { taskId } from "../tasks/model";
import { weekdayLabel } from "../time/model";
import { Button } from "../ui/Button";
import { FieldMessage, Input, Textarea } from "../ui/Input";
import { IconCheck, IconClock, IconPlay, IconPlus } from "../ui/icons";
import {
  formatDay,
  formString,
  type Routine,
  usePortfolioWrite,
  weekdays,
} from "./model";
import { AgentMark, Field, Heading, Select } from "./Parts";

type Run = Routine["recent"][number];
const weights = {
  easy: "webAsse.easy",
  hard: "webAsse.hard",
  big: "labels.weightBig",
} as const;
const skipLabel = {
  reverted: "webAsse.rueckgaengigGemacht",
  "previous-open": "webAsse.uebersprungenAufgabeNochOffen",
  unavailable: "webAsse.uebersprungenZielNichtVerfuegbar",
} as const;
function schedule(routine: Routine, t: Translate, language: Language) {
  const days =
    routine.weekdays.length === 7
      ? t("webAsse.taeglich")
      : routine.weekdays
          .map((day) => weekdayLabel(day - 1, language))
          .join(", ");
  const interval =
    routine.everyWeeks === 1
      ? ""
      : t("webAsse.routineInterval", { weeks: routine.everyWeeks });
  return t("webAsse.routineSchedule", {
    days:
      routine.weekdays.length === 7 && interval
        ? t("webAsse.jedenTagDerStartwoche")
        : days,
    interval,
    time: routine.time,
  });
}

export function RoutineSummary({
  routine,
  openTask,
  compact = false,
  children,
}: {
  routine: Routine;
  openTask: (num: number) => void;
  compact?: boolean;
  children?: React.ReactNode;
}) {
  const language = useLanguage();
  const t = useT();
  const agent = routine.assigneeKind === "agent";
  return (
    <article className="asse-routine glass-tile">
      <div className="asse-routine-head">
        <span className="asse-routine-symbol" aria-hidden="true">
          <IconClock size={19} />
        </span>
        <div>
          <h3>{routine.title}</h3>
          <p>{schedule(routine, t, language)}</p>
        </div>
        {routine.pausedAt ? (
          <span className="asse-pill">{t("webAsse.pausiert")}</span>
        ) : (
          agent && <AgentMark>@{routine.assignee}</AgentMark>
        )}
      </div>
      {routine.agentWritten && (
        <p className="asse-routine-note">
          {t("webAsse.erstelltEntwuerfeZurFreigabe")}
        </p>
      )}
      {!agent && !compact && (
        <p className="asse-routine-note">
          @{routine.assignee} · {t(weights[routine.weight])}
        </p>
      )}
      <div className="asse-routine-stat">
        {routine.total ? (
          <>
            <strong>
              {t("webAsse.vonErledigt", {
                completed: routine.completed,
                total: routine.total,
              })}
            </strong>
            {routine.since && (
              <span>
                {t("webAsse.seit")} {formatDay(routine.since, language)}
              </span>
            )}
          </>
        ) : (
          <span>{t("webAsse.wartetAufDenErsten")}</span>
        )}
      </div>
      {!!routine.recent.length && (
        <RunList
          runs={routine.recent.slice(0, compact ? 2 : 4)}
          openTask={openTask}
        />
      )}
      {children}
    </article>
  );
}

function RunList({
  runs,
  openTask,
}: {
  runs: Run[];
  openTask: (num: number) => void;
}) {
  const language = useLanguage();
  const t = useT();
  return (
    <ul className="asse-runs">
      {runs.map((run) => (
        <li key={run.id}>
          <span className="asse-run-icon" aria-hidden="true">
            {run.taskStatus === "done" ? (
              <IconCheck size={14} />
            ) : (
              <IconClock size={14} />
            )}
          </span>
          <div>
            <time dateTime={run.scheduledOn ?? run.at}>
              {formatDay(run.scheduledOn ?? run.at, language)}
            </time>
            {run.task && run.taskStatus ? (
              <button
                className="asse-task-link"
                type="button"
                onClick={() => run.task && openTask(run.task)}
              >
                {taskId(run.task)} · {t(statusKey[run.taskStatus])}
              </button>
            ) : (
              run.skipped && <span>{t(skipLabel[run.skipped])}</span>
            )}
            {run.evidence && <p>{run.evidence}</p>}
          </div>
        </li>
      ))}
    </ul>
  );
}

export function RoutineSection({
  assetId,
  openTask,
}: {
  assetId?: string;
  openTask: (num: number) => void;
}) {
  const t = useT();
  const [editing, setEditing] = useState<string>();
  const [history, setHistory] = useState<string>();
  const { data: routines, isError } = useQuery(
    opQuery("routine.list", { assetId }),
  );
  const { write, busy } = usePortfolioWrite();
  const close = () => setEditing(undefined);
  return (
    <section className="asse-routine-section">
      <Heading
        action={
          !editing && (
            <Button
              variant={assetId ? "secondary" : "primary"}
              icon={<IconPlus />}
              className="min-h-10"
              onClick={() => setEditing("new")}
            >
              {t("webAsse.neueRoutine")}
            </Button>
          )
        }
      >
        {t("webAsse.routinen")}
      </Heading>
      {editing === "new" && <RoutineForm assetId={assetId} close={close} />}
      {isError && (
        <p role="alert" className="asse-notice">
          {t("webAsse.dieRoutinenKonntenNicht")}
        </p>
      )}
      {!routines && !isError && (
        <p className="asse-notice">{t("webAsse.routinenWerdenGeladen")}</p>
      )}
      {!editing && routines?.length === 0 && (
        <p className="asse-notice glass-tile rounded-[18px]">
          {t("webAsse.planeHierEineAufgabe")}
        </p>
      )}
      <div className={assetId ? "asse-routine-stack" : "asse-routine-grid"}>
        {routines?.map((row) =>
          editing === row.id ? (
            <RoutineForm
              key={row.id}
              routine={row}
              assetId={assetId}
              close={close}
            />
          ) : (
            <RoutineSummary key={row.id} routine={row} openTask={openTask}>
              <div className="asse-routine-actions">
                <Button
                  size="sm"
                  icon={<IconPlay size={13} />}
                  disabled={busy}
                  onClick={async () => {
                    const result = await write("routine.run", { id: row.id });
                    if (result && "task" in result) openTask(result.task);
                  }}
                >
                  {t("webAsse.jetztAusfuehren")}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() =>
                    void write(
                      row.pausedAt ? "routine.resume" : "routine.pause",
                      { id: row.id },
                    )
                  }
                >
                  {row.pausedAt
                    ? t("webAsse.fortsetzen")
                    : t("webAsse.pausieren")}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => setEditing(row.id)}
                >
                  {t("webAsse.bearbeiten")}
                </Button>
                {!!row.total && (
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-expanded={history === row.id}
                    onClick={() =>
                      setHistory(history === row.id ? undefined : row.id)
                    }
                  >
                    {t("webAsse.alleLaeufe")}
                  </Button>
                )}
              </div>
              {history === row.id && (
                <RoutineHistory id={row.id} openTask={openTask} />
              )}
            </RoutineSummary>
          ),
        )}
      </div>
    </section>
  );
}

function RoutineHistory({
  id,
  openTask,
}: {
  id: string;
  openTask: (num: number) => void;
}) {
  const t = useT();
  const { data, isError } = useQuery(opQuery("routine.runs", { id }));
  return data ? (
    <RunList runs={data} openTask={openTask} />
  ) : (
    <p className="asse-notice">
      {isError
        ? t("webAsse.dieLaeufeKonntenNicht")
        : t("webAsse.laeufeWerdenGeladen")}
    </p>
  );
}

function RoutineForm({
  routine,
  assetId,
  close,
}: {
  routine?: Routine;
  assetId?: string;
  close: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const { list: projects } = useProjects();
  const { list: actors } = useActors();
  const me = useMe();
  const asse = useAreaOn("asse");
  const { data: levers } = useQuery({
    ...opQuery("asset.list", { kind: "hebel" }),
    enabled: asse,
  });
  const [error, setError] = useState("");
  const { write, busy } = usePortfolioWrite();
  return (
    <form
      className="asse-form asse-routine-form glass-tile"
      onSubmit={async (event) => {
        event.preventDefault();
        const data = new FormData(event.currentTarget);
        const chosen = data.getAll("weekdays").map(Number);
        if (!chosen.length) {
          setError(t("webAsse.weekdayRequired"));
          return;
        }
        setError("");
        const input = {
          title: formString(data, "title"),
          body: formString(data, "body"),
          project: formString(data, "project"),
          assignee: formString(data, "assignee"),
          weight: formString(data, "weight") as Routine["weight"],
          time: formString(data, "time"),
          everyWeeks: Number(formString(data, "everyWeeks")),
          weekdays: chosen,
          ...(asse
            ? { assetId: assetId ?? (formString(data, "assetId") || null) }
            : {}),
        };
        if (
          routine
            ? await write("routine.update", { id: routine.id, ...input })
            : await write("routine.create", input)
        )
          close();
      }}
    >
      <Field label={t("webAsse.aufgabentitel")}>
        <Input
          required
          maxLength={inputLimit("title", me.kind)}
          name="title"
          defaultValue={routine?.title}
          placeholder={t("webAsse.wasSollRegelmaessigPassieren")}
        />
      </Field>
      <Field label={t("errors.fieldTimelineBody")}>
        <Textarea
          name="body"
          maxLength={inputLimit("body", me.kind)}
          defaultValue={routine?.body ?? ""}
          placeholder={t("webAsse.wasGehoertDazu")}
        />
      </Field>
      <div className="asse-form-grid">
        <Field label={t("labels.fieldProject")}>
          <Select required name="project" defaultValue={routine?.project ?? ""}>
            <option value="" disabled>
              {t("webAsse.projektWaehlen")}
            </option>
            {projects.map(({ slug, name }) => (
              <option key={slug} value={slug}>
                {name}
              </option>
            ))}
          </Select>
        </Field>
        <Field label={t("webAsse.zustaendig")}>
          <Select
            required
            name="assignee"
            defaultValue={routine?.assignee ?? me.handle}
          >
            {actors.map(({ handle, name, kind }) => (
              <option key={handle} value={handle}>
                {name}
                {kind === "agent" ? t("webAsse.agent") : ""}
              </option>
            ))}
          </Select>
        </Field>
        <Field label={t("labels.fieldWeight")}>
          <Select name="weight" defaultValue={routine?.weight ?? "easy"}>
            {Object.entries(weights).map(([key, label]) => (
              <option key={key} value={key}>
                {t(label)}
              </option>
            ))}
          </Select>
        </Field>
        {asse && !assetId && (
          <Field label={t("webAsse.hebel")}>
            <Select name="assetId" defaultValue={routine?.assetId ?? ""}>
              <option value="">{t("webAsse.ohneHebel")}</option>
              {levers?.map(({ id, title }) => (
                <option key={id} value={id}>
                  {title}
                </option>
              ))}
            </Select>
          </Field>
        )}
        <Field label={t("webAsse.uhrzeitBerlin")}>
          <Input
            type="time"
            required
            name="time"
            defaultValue={routine?.time ?? "09:00"}
          />
        </Field>
        <Field label={t("webAsse.abstandInWochen")}>
          <Input
            type="number"
            min={1}
            max={52}
            required
            name="everyWeeks"
            defaultValue={routine?.everyWeeks ?? 1}
          />
        </Field>
      </div>
      <fieldset className="asse-weekdays">
        <legend>{t("webAsse.wochentage")}</legend>
        <div>
          {weekdays.map((day, i) => (
            <label key={day}>
              <input
                type="checkbox"
                className="sr-only"
                name="weekdays"
                value={i + 1}
                defaultChecked={routine?.weekdays.includes(i + 1) ?? true}
              />
              <span>{weekdayLabel(i, language)}</span>
            </label>
          ))}
        </div>
      </fieldset>
      <FieldMessage>{error}</FieldMessage>
      <div className="asse-form-actions">
        {routine && (
          <Button
            variant="ghost"
            className="mr-auto text-glut"
            disabled={busy}
            onClick={async () => {
              if (
                await write(
                  "routine.remove",
                  { id: routine.id },
                  t("webAsse.routineRemoved"),
                )
              )
                close();
            }}
          >
            {t("webAsse.entfernen")}
          </Button>
        )}
        <Button variant="ghost" onClick={close}>
          {t("webAsse.abbrechen")}
        </Button>
        <Button type="submit" variant="primary" disabled={busy}>
          {t("settings.save")}
        </Button>
      </div>
    </form>
  );
}

export function RoutinesPage({
  openTask,
}: {
  openTask: (num: number) => void;
}) {
  return <RoutineSection openTask={openTask} />;
}
