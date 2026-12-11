import { useQueries, useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useActors, useWorkspaceLanguage } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { weightKey } from "../tasks/labels";
import { Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Textarea } from "../ui/Input";
import { IconClock, IconComment } from "../ui/icons";
import { toast } from "../ui/Toast";
import { useTimeSettings, useTimeWrite } from "./actions";
import { EntryLine } from "./Day";
import {
  clockTime,
  dayLabel,
  duration,
  type Finding,
  findingText,
  freezeReason,
  localDate,
  plusDays,
  reviewTaskText,
} from "./model";
import { RangePicker, useRange } from "./Report";
import { Sweep } from "./Sweep";
import { Quiet, TimeSection } from "./ui";
import { WeekGrid } from "./Week";

type Review = { actor: string; week: string };
const rank = { error: 0, warning: 1, info: 2 } as const;

export function TeamTime({
  today,
  openReview,
}: {
  today: string;
  openReview?: Review;
}) {
  const language = useLanguage();
  const t = useT();
  const range = useRange(today);
  const actors = useActors();
  const openTask = useOpenTask();
  const { zone } = useTimeSettings();
  const [picked, setPicked] = useState<Review | null | undefined>();
  const [detail, setDetail] = useState<Finding>();
  const review = picked === undefined ? openReview : picked;
  const overview = useQuery({
    ...opQuery("time.overview", range.range),
    enabled: range.valid,
  });
  const audit = useQuery({
    ...opQuery("time.audit", range.range),
    enabled: range.valid,
  });
  const report = useQuery({
    ...opQuery("time.report", {
      ...range.range,
      groupBy: ["task"],
      finishedOnly: true,
    }),
    enabled: range.valid,
  });
  const top = [...(report.data?.rows ?? [])]
    .filter((row) => row.key)
    .sort((a, b) => b.seconds - a.seconds)
    .slice(0, 7);
  const tasks = useQueries({
    queries: top.map((row) => opQuery("task.get", { id: row.key ?? "" })),
  });
  const findings = [...(audit.data?.findings ?? [])].sort(
    (a, b) => rank[a.severity] - rank[b.severity],
  );
  const grouped = new Map<string, Finding[]>();
  for (const finding of findings) {
    const key = finding.people[0] ?? "";
    const list = grouped.get(key) ?? [];
    list.push(finding);
    grouped.set(key, list);
  }
  return (
    <div className="space-y-6">
      <Sweep
        pending={overview.data?.pendingWeeks ?? []}
        open={(next) => setPicked(next)}
      />
      <RangePicker model={range} />
      {!range.valid && (
        <FieldMessage>{t("webTime.waehleEinEnddatumNach")}</FieldMessage>
      )}
      {overview.isError && (
        <FieldMessage>{errorText(overview.error)}</FieldMessage>
      )}
      <div className="grid grid-cols-1 items-start gap-4 xl:grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)]">
        <TimeSection title={t("webTime.teamzeit")}>
          <div className="divide-y divide-line">
            {overview.data?.people.map((person) => {
              const profile = actors.byHandle.get(person.handle);
              const timer = person.currentTimer;
              return (
                <div
                  key={person.id}
                  className="space-y-2 py-3 first:pt-0 last:pb-0"
                >
                  <div className="flex items-start gap-2.5">
                    <Avatar actor={profile ?? { ...person, kind: "human" }} />
                    <div className="min-w-0 flex-1">
                      <p className="truncate font-semibold">{person.name}</p>
                      {profile && !profile.signedIn && (
                        <p className="text-[12px] text-text-3">
                          {t("webTime.nochNichtAngemeldet")}
                        </p>
                      )}
                    </div>
                    <span className="shrink-0 font-mono text-meta text-text-2">
                      {t("webTime.std8", {
                        duration: duration(person.seconds),
                      })}
                    </span>
                  </div>
                  {timer && (
                    <button
                      type="button"
                      className="flex max-w-full items-center gap-1.5 truncate py-1 text-left text-meta text-strom"
                      onClick={() => {
                        if (timer.task) openTask(timer.task.num);
                      }}
                      disabled={!timer.task}
                    >
                      <IconClock size={14} />
                      <span className="truncate">
                        {timer.task?.title ??
                          timer.project?.name ??
                          t("webTime.timerLaeuft")}
                      </span>
                      <span className="shrink-0 text-text-3">
                        {t("webTime.seit")} {clockTime(timer.startedAt, zone)}
                      </span>
                    </button>
                  )}
                  <p className="flex flex-wrap gap-x-3 text-[12px] text-text-3">
                    <span>
                      {t("webTime.abrechenbar2", {
                        round: Math.round(person.billableShare * 100),
                      })}
                    </span>
                    <span
                      title={person.daysWithoutTime
                        .flatMap((day) =>
                          day ? dayLabel(day, undefined, language) : [],
                        )
                        .join(", ")}
                    >
                      {person.daysWithoutTime.length}{" "}
                      {person.daysWithoutTime.length === 1
                        ? t("webTime.tag")
                        : t("webTime.tage")}{" "}
                      {t("webTime.ohneZeit")}
                    </span>
                    {person.lastActivity && (
                      <span>
                        {t("webTime.zuletzt")}{" "}
                        {dayLabel(
                          localDate(person.lastActivity, zone),
                          undefined,
                          language,
                        )}
                      </span>
                    )}
                  </p>
                </div>
              );
            })}
            {!overview.data && !overview.isError && range.valid && (
              <Quiet>{t("webTime.teamzeitWirdGeladen")}</Quiet>
            )}
          </div>
        </TimeSection>
        <div className="space-y-4">
          <TimeSection title={t("webTime.zeitAufAufgaben")}>
            {!top.length && <Quiet>{t("webTime.keineZeitAufAufgaben")}</Quiet>}
            <div className="divide-y divide-line">
              {top.map((row, i) => (
                <div
                  className="grid grid-cols-[minmax(0,1fr)_auto] gap-2 py-2 text-meta"
                  key={row.key}
                >
                  <button
                    type="button"
                    className="min-w-0 truncate text-left hover-fine:text-strom"
                    onClick={() => openTask(Number(row.key?.slice(2)))}
                  >
                    {row.label}
                  </button>
                  <span className="font-mono">{duration(row.seconds)}</span>
                  <span className="text-[12px] text-text-3">
                    {row.key}
                    {tasks[i].data
                      ? ` · ${t(weightKey[tasks[i].data.weight])}`
                      : ""}
                  </span>
                </div>
              ))}
            </div>
          </TimeSection>
        </div>
      </div>
      <TimeSection
        title={t("webTime.auffaelligkeiten")}
        action={
          <span className="font-mono text-meta text-text-2">
            {audit.data?.findings.length ?? "–"}
          </span>
        }
      >
        {audit.isError && <FieldMessage>{errorText(audit.error)}</FieldMessage>}
        {!findings.length && audit.data && (
          <Quiet>{t("webTime.keineAuffaelligkeitenImZeitraum")}</Quiet>
        )}
        <div className="grid gap-3 lg:grid-cols-2">
          {[...grouped].map(([handle, items]) => (
            <details
              key={handle}
              className="rounded-card border border-line p-3"
            >
              <summary className="cursor-pointer text-meta font-semibold">
                {actors.byHandle.get(handle)?.name ?? handle}{" "}
                <span className="ml-1 font-mono text-text-3">
                  {items.length}
                </span>
              </summary>
              <ul className="mt-1 divide-y divide-line">
                {items.map((item) => (
                  <li
                    key={JSON.stringify([
                      item.kind,
                      item.date,
                      item.entries,
                      item.tasks,
                    ])}
                  >
                    <button
                      type="button"
                      className="flex min-h-10 w-full items-center gap-2 py-1.5 text-left text-meta hover-fine:text-text"
                      onClick={() => setDetail(item)}
                    >
                      <span
                        className={`size-1.5 shrink-0 rounded-full ${item.severity === "error" ? "bg-glut" : item.severity === "warning" ? "bg-bernstein" : "bg-strom"}`}
                      />
                      {findingText(item, language)}
                    </button>
                  </li>
                ))}
              </ul>
            </details>
          ))}
        </div>
      </TimeSection>
      <Dialog
        open={Boolean(detail)}
        onOpenChange={(open) => {
          if (!open) setDetail(undefined);
        }}
        title={t("webTime.auffaelligkeitPruefen")}
        className="max-h-[80vh] overflow-y-auto"
      >
        {detail && <FindingDetail finding={detail} />}
      </Dialog>
      <Dialog
        open={Boolean(review)}
        onOpenChange={(open) => {
          if (!open) setPicked(null);
        }}
        title={
          review
            ? t("webTime.wochePruefen", {
                value: actors.byHandle.get(review.actor)?.name ?? review.actor,
              })
            : t("webTime.wochePruefen2")
        }
        className="max-h-[86vh] overflow-y-auto sm:!w-[min(940px,calc(100vw-32px))]"
      >
        {review && (
          <WeekReview
            key={`${review.actor}:${review.week}`}
            review={review}
            today={today}
            close={() => setPicked(null)}
          />
        )}
      </Dialog>
    </div>
  );
}

function WeekReview({
  review,
  today,
  close,
}: {
  review: Review;
  today: string;
  close: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const audit = useQuery(
    opQuery("time.audit", {
      actor: review.actor,
      from: review.week,
      to: plusDays(review.week, 6),
    }),
  ).data;
  const sheet = useQuery(opQuery("time.week", review)).data;
  const { write, busy } = useTimeWrite();
  const [returning, setReturning] = useState(false);
  const [note, setNote] = useState("");
  const id = useId();
  const decide = (approved: boolean) => {
    void (
      approved
        ? write(
            "time.approve",
            { ...review, revision: sheet?.revision },
            t("webTime.wocheFreigegeben"),
          )
        : write(
            "time.reject",
            { ...review, note },
            t("webTime.wocheZurueckgegeben"),
          )
    )
      .then(close)
      .catch((error) => toast.error(errorText(error)));
  };
  return (
    <div className="space-y-4 p-5">
      <WeekGrid week={review.week} actor={review.actor} today={today} review />
      <TimeSection title={t("webTime.auffaelligkeiten")}>
        {audit?.findings.length ? (
          <ul className="space-y-1 text-meta text-text-2">
            {audit.findings.map((item) => (
              <li
                key={JSON.stringify([
                  item.kind,
                  item.date,
                  item.entries,
                  item.tasks,
                ])}
              >
                {findingText(item, language)}
              </li>
            ))}
          </ul>
        ) : (
          <Quiet>{t("webTime.keineAuffaelligkeiten")}</Quiet>
        )}
      </TimeSection>
      {sheet?.state === "submitted" && (
        <div>
          {returning && (
            <label htmlFor={id} className="time-field mb-3">
              {t("webTime.wasSollGeprueftWerden")}
              <Textarea
                id={id}
                value={note}
                onChange={(event) => setNote(event.target.value)}
              />
            </label>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            <Button
              variant="secondary"
              disabled={busy || (returning && !note.trim())}
              onClick={() => {
                if (returning) decide(false);
                else setReturning(true);
              }}
            >
              {t("webTime.zurueckgeben")}
            </Button>
            <Button
              variant="primary"
              disabled={busy || !sheet}
              onClick={() => decide(true)}
            >
              {t("webTime.wocheFreigeben")}
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

function FindingDetail({ finding }: { finding: Finding }) {
  const language = useLanguage();
  const t = useT();
  const { config, zone } = useTimeSettings();
  const person = finding.people[0];
  const query = useQuery({
    ...opQuery("time.list", {
      actor: "*",
      ids: finding.entries.slice(0, 500),
      limit: 500,
    }),
    enabled: Boolean(finding.entries.length),
  });
  const rows =
    query.data?.entries.filter((entry) => finding.entries.includes(entry.id)) ??
    [];
  const workspaceLanguage = useWorkspaceLanguage();
  const [comment, setComment] = useState("");
  const id = useId();
  const { write, busy } = useTimeWrite();
  return (
    <div className="space-y-3 p-5">
      <p className="text-body text-bernstein">
        {findingText(finding, language)}
      </p>
      <div className="divide-y divide-line">
        {rows.map((entry) => (
          <EntryLine
            key={entry.id}
            entry={entry}
            lock={freezeReason(entry, config, zone, undefined, language)}
          />
        ))}
      </div>
      {finding.entries.length > 0 && rows.length === 0 && query.isSuccess && (
        <Quiet>{t("webTime.dieEintraegeSindNicht")}</Quiet>
      )}
      {finding.tasks[0] && (
        <form
          className="space-y-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (!comment.trim()) return;
            void write(
              "comment.add",
              { id: finding.tasks[0], text: comment },
              t("webTime.commentAdded"),
            )
              .then(() => setComment(""))
              .catch((error) => toast.error(errorText(error)));
          }}
        >
          <label htmlFor={id} className="time-field">
            {t("webTime.kommentarZuZ")}
            {finding.tasks[0]}
            <Textarea
              id={id}
              value={comment}
              onChange={(event) => setComment(event.target.value)}
            />
          </label>
          <Button
            type="submit"
            variant="secondary"
            icon={<IconComment size={15} />}
            disabled={!comment.trim() || busy}
          >
            {t("webTime.kommentieren")}
          </Button>
        </form>
      )}
      {person && (
        <Button
          variant="primary"
          disabled={busy}
          onClick={() => {
            void write(
              "task.create",
              {
                ...reviewTaskText(finding, workspaceLanguage),
                assignee: person,
                project: rows[0]?.project?.slug,
              },
              t("webTime.questionCreated"),
            ).catch((error) => toast.error(errorText(error)));
          }}
        >
          {t("webTime.beiNachfragen", { person })}
        </Button>
      )}
    </div>
  );
}
