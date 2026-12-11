import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { OpOutput } from "@zack/core";
import { fieldLimits } from "@zack/core/text-limits";
import { useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { useAreaOn } from "../shell/areas";
import { useMe } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { ActorName } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Input } from "../ui/Input";
import { toast } from "../ui/Toast";
import { taskId, timeAgo } from "./model";

type AgentRun = OpOutput<"run.list">[number];

const activeRuns = {
  ...opQuery("run.list", { active: true, limit: 500 }),
  refetchInterval: 30_000,
};

/** How a run ended, and the light that says so: Glut needs you, Bernstein is stuck. */
const outcome: Record<AgentRun["state"], { label: PlainKey; light: string }> = {
  running: { label: "webTasks.runLeaseExpired", light: "bg-text-3" },
  succeeded: { label: "webTasks.runSucceeded", light: "bg-glut" },
  blocked: { label: "webTasks.runBlocked", light: "bg-bernstein" },
  needs_input: { label: "webTasks.runNeedsInput", light: "bg-glut" },
  cancelled: { label: "webTasks.runCancelled", light: "bg-text-3" },
  lost: { label: "webTasks.runLost", light: "bg-text-3" },
};

const dot = (
  <span aria-hidden="true" className="text-text-3">
    ·
  </span>
);

const agentOf = (run: AgentRun) =>
  ({ kind: "agent", handle: run.handle, name: run.handle }) as const;

/**
 * A live run in one line: the Schimmer bar, who, since when, and the way to
 * stop it. `bare` is for a task row, which already names the agent and shows
 * the bar.
 */
function RunStatus({ run, bare = false }: { run: AgentRun; bare?: boolean }) {
  const t = useT();
  const language = useLanguage();
  const me = useMe();
  const client = useQueryClient();
  const cancel = useMutation({
    mutationFn: () => op("run.cancel", { id: run.id }),
    onSuccess: () => client.invalidateQueries({ queryKey: opKey("run.list") }),
    onError: (error) => toast.error(errorText(error, language)),
  });
  const canCancel = me.kind === "human" || me.handle === run.handle;
  return (
    <div className="relative z-10 flex min-h-[30px] min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-meta text-text-2">
      {run.cancelRequestedAt ? (
        <span className="min-w-0 break-words text-bernstein">
          {run.executor === "t3" && !run.workerId
            ? t("webTasks.cancelRequestedT3")
            : t("webTasks.cancelRequested")}
        </span>
      ) : run.state === "needs_input" ? (
        <span className="text-glut">{t("webTasks.runNeedsInput")}</span>
      ) : bare ? (
        t("webTasks.started")
      ) : (
        <span className="flex items-center gap-2 text-strom-ink">
          <span className="livebar" aria-hidden="true" />
          {t("webTasks.running")}
        </span>
      )}
      {!bare && (
        <>
          {dot}
          <ActorName actor={agentOf(run)} />
        </>
      )}
      {(!bare || run.cancelRequestedAt) && dot}
      <span className="tabular" suppressHydrationWarning>
        {timeAgo(run.startedAt, undefined, language)}
      </span>
      {canCancel && !run.cancelRequestedAt && (
        <Button
          size="sm"
          variant="ghost"
          className={cx(
            "-my-1 max-sm:h-11 pointer-coarse:h-11",
            !bare && "ml-auto",
          )}
          disabled={cancel.isPending}
          onClick={() => cancel.mutate()}
        >
          {t("webTasks.cancel")}
        </Button>
      )}
    </div>
  );
}

/** Under a task's row while an agent runs it. */
export function TaskRunStatus(props: { task: number }) {
  return useAreaOn("runner") ? <TaskRunStatusContent {...props} /> : null;
}

function TaskRunStatusContent({ task }: { task: number }) {
  const { data: run } = useQuery({
    ...activeRuns,
    select: (data) => data.find((candidate) => candidate.task === task),
  });
  return run && <RunStatus run={run} bare />;
}

/** In the task panel: every run of this task, newest first. */
export function RunAcknowledgement({
  task,
  uncertain,
}: {
  task: number;
  uncertain: string | null;
}) {
  const t = useT();
  const language = useLanguage();
  const me = useMe();
  const client = useQueryClient();
  const confirm = useMutation({
    mutationFn: (uncertainRunId: string) =>
      op("run.acknowledge", { task, uncertainRunId }),
    onSuccess: () => client.invalidateQueries({ queryKey: opKey("task.get") }),
    onError: (error) => toast.error(errorText(error, language)),
  });
  if (!uncertain) return null;
  return (
    <section className="text-meta text-bernstein">
      <p>{t("webTasks.uncertainWarning")}</p>
      {me.kind === "human" && (
        <Button
          size="sm"
          variant="ghost"
          disabled={confirm.isPending}
          onClick={() => confirm.mutate(uncertain)}
        >
          {t("webTasks.uncertainAcknowledge")}
        </Button>
      )}
    </section>
  );
}

export function TaskRunHistory(props: { task: number }) {
  return useAreaOn("runner") ? <TaskRunHistoryContent {...props} /> : null;
}

function TaskRunHistoryContent({ task }: { task: number }) {
  const t = useT();
  const language = useLanguage();
  const { data } = useQuery({
    ...opQuery("run.list", { task }),
    refetchInterval: 30_000,
  });
  if (!data?.length) return null;
  return (
    <section className="flex flex-col gap-1.5" aria-labelledby="runs-heading">
      <h3 id="runs-heading" className="text-meta font-semibold text-text-2">
        {t("webTasks.agentRunsHeading")}
      </h3>
      <ul className="flex flex-col gap-2.5">
        {data.map((run) => (
          <li
            key={run.id}
            className="relative pl-3.5 text-meta text-text-2 before:absolute before:inset-y-0.5 before:left-0 before:w-0.5 before:rounded-full before:[background:var(--schimmer-line)]"
          >
            {run.active ? (
              <RunStatus run={run} />
            ) : (
              <p className="flex min-h-[30px] flex-wrap items-center gap-x-2">
                <span
                  aria-hidden="true"
                  className={cx(
                    "size-[7px] shrink-0 rounded-full",
                    outcome[run.state].light,
                  )}
                />
                <span className="font-medium text-text">
                  {t(outcome[run.state].label)}
                </span>
                {dot}
                <ActorName actor={agentOf(run)} />
                {dot}
                <span className="tabular" suppressHydrationWarning>
                  {timeAgo(run.startedAt, undefined, language)}
                </span>
              </p>
            )}
            <p className="break-words">
              {run.machine && `${run.machine} · `}
              {run.executor}
            </p>
            {run.finalMessage && run.finalMessage !== run.evidence && (
              <p className="break-words text-text">{run.finalMessage}</p>
            )}
            {run.evidence && (
              <p className="break-words text-text">{run.evidence}</p>
            )}
            <RunDetails run={run} />
            {run.url && (
              <a
                className="mt-1 inline-block rounded-[4px] text-text underline decoration-contrast/35 underline-offset-2 outline-none hover-fine:decoration-text focus-visible:outline-solid"
                href={run.url}
              >
                {t("webTasks.pullRequest")}
              </a>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

function RunDetails({ run }: { run: AgentRun }) {
  const t = useT();
  const language = useLanguage();
  const me = useMe();
  const client = useQueryClient();
  const [opened, setOpened] = useState(false);
  const activity = useQuery({
    ...opQuery("run.output", { id: run.id }),
    enabled: opened,
    refetchInterval: opened && run.active ? 5000 : false,
  });
  const respond = useMutation({
    mutationFn: (answer: string) => op("run.resume", { id: run.id, answer }),
    onSuccess: () => client.invalidateQueries({ queryKey: opKey("run.list") }),
    onError: (error) => toast.error(errorText(error, language)),
  });
  return (
    <>
      {run.awaitingAnswer && me.kind === "human" && (
        <form
          className="my-2 flex flex-wrap gap-2"
          action={(data) => {
            respond.mutate(String(data.get("answer") ?? ""));
          }}
        >
          <Input
            name="answer"
            aria-label={t("webTasks.sessionAnswerLabel")}
            placeholder={t("webTasks.sessionAnswerPlaceholder")}
            maxLength={fieldLimits.runAnswer}
            required
          />
          <Button size="sm" type="submit" disabled={respond.isPending}>
            {t("webTasks.resumeSession")}
          </Button>
        </form>
      )}
      {run.hasOutput && (
        <details
          className="mt-1"
          onToggle={(event) => setOpened(event.currentTarget.open)}
        >
          <summary className="cursor-pointer">
            {t("webTasks.latestOutput")}
          </summary>
          <pre className="mt-1 whitespace-pre-wrap break-words">
            {activity.data
              ? (activity.data.output ?? "")
              : activity.isError
                ? errorText(activity.error, language)
                : t("webTasks.loading")}
          </pre>
        </details>
      )}
    </>
  );
}

/** On the team page: what agents are running right now. */
export function TeamRuns() {
  return useAreaOn("runner") ? <TeamRunsContent /> : null;
}

function TeamRunsContent() {
  const t = useT();
  const { data } = useQuery(activeRuns);
  const open = useOpenTask();
  if (!data?.length) return null;
  return (
    <section
      className="glass-tile relative mb-4 overflow-hidden rounded-[22px] px-5 pt-4 pb-3 before:absolute before:inset-x-0 before:top-0 before:h-0.5 before:[background:var(--schimmer-line)]"
      aria-labelledby="team-runs-heading"
    >
      <h2
        id="team-runs-heading"
        className="pb-1 text-eyebrow font-semibold text-text-2"
      >
        {t("webTasks.activeAgentRuns")}
      </h2>
      <ul className="flex flex-col divide-y divide-line">
        {data.map((run) => (
          <li
            key={run.id}
            className="grid items-center gap-x-6 py-2 sm:grid-cols-[minmax(0,1fr)_auto]"
          >
            <button
              type="button"
              className="min-w-0 truncate rounded-[4px] text-left text-body font-medium text-text outline-none hover-fine:underline focus-visible:outline-solid max-sm:whitespace-normal"
              onClick={() => open(run.task)}
            >
              <span className="mr-2 font-mono text-[12px] font-normal text-text-3">
                {taskId(run.task)}
              </span>
              {run.title}
            </button>
            <RunStatus run={run} />
          </li>
        ))}
      </ul>
    </section>
  );
}
