import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { OpOutput } from "@zack/core";
import { formatDate, type Language, translator } from "@zack/i18n";
import { useState } from "react";
import { ChangeDetail } from "../../history/ChangeDetail";
import { excerpt, fieldChange } from "../../history/describe";
import { useLanguage, useT } from "../../i18n";
import { errorText, op, opQuery } from "../../lib/api";
import { useActors, useProjects } from "../../shell/data";
import { ActorName } from "../../ui/Avatar";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { IconChevron, IconUndo } from "../../ui/icons";
import { toast } from "../../ui/Toast";
import { priorityKey, statusKey, weightKey } from "../labels";
import { type Actor, timeAgo } from "../model";

type Event = OpOutput<"history.list">[number];

const viaLabel: Partial<Record<Event["via"], string>> = {
  cli: "CLI",
  mcp: "MCP",
  slack: "Slack",
  api: "API",
};

const formatLongDate = (language: Language, iso: string) =>
  formatDate(language, new Date(`${iso}T12:00:00`), {
    day: "numeric",
    month: "long",
    year: "numeric",
  });

type TaskHistoryLine = {
  text: string;
  detail?: string;
};

/** One summary + optional quoted first line per audited change. */
export function describeTaskEvent(
  event: Event,
  byId: Map<string, Actor>,
  language: Language,
): TaskHistoryLine {
  const t = translator(language);
  const after = (event.after ?? {}) as Record<string, unknown>;
  const before = (event.before ?? {}) as Record<string, unknown>;
  const str = (value: unknown) => (typeof value === "string" ? value : "");
  switch (event.op) {
    case "source.ingest":
    case "source.voice": {
      const handoff =
        event.op === "source.voice"
          ? after.sourceId === null
          : typeof after.sourceId === "string" && after.status === "todo";
      return {
        text:
          handoff &&
          event.entity === "task" &&
          event.before == null &&
          after.assigneeId == null
            ? t("serverErrors.auditAiHandedOff")
            : event.op,
      };
    }
    case "task.create":
      return { text: t("webTasks.historyCreated") };
    case "task.status":
    case "task.claim": {
      const key = statusKey[after.status as keyof typeof statusKey];
      return {
        text: t("webTasks.historyStatus", {
          status: key ? t(key) : String(after.status ?? ""),
        }),
      };
    }
    case "task.approve":
      return { text: t("webTasks.historyApproved") };
    case "task.reject":
      return { text: t("webTasks.historyRejected") };
    case "task.decline":
      return { text: t("webTasks.historyDeclined") };
    case "task.assign": {
      const who = byId.get(String(after.assigneeId));
      return {
        text: who
          ? t("webTasks.historyAssignedTo", {
              name: who.kind === "agent" ? who.handle : who.name,
            })
          : t("webTasks.historyUnassigned"),
      };
    }
    case "todo.plan": {
      const on = str(after.plannedOn);
      return {
        text: on
          ? t("webTasks.historyPlannedFor", {
              date: formatLongDate(language, on),
            })
          : t("webTasks.historyPlanCleared"),
      };
    }
    case "task.update": {
      if (event.entity === "comment") {
        return {
          text: t("webTasks.historySuggested"),
          detail: excerpt(after.body, 96, language),
        };
      }
      const changed = Object.keys(after).filter(
        (key) =>
          key !== "updatedAt" &&
          JSON.stringify(after[key]) !== JSON.stringify(before[key]),
      );
      if (changed.includes("priority")) {
        const key = priorityKey[after.priority as keyof typeof priorityKey];
        return {
          text: t("webTasks.historyPriority", {
            priority: key ? t(key) : String(after.priority ?? ""),
          }),
        };
      }
      if (changed.includes("weight")) {
        const key = weightKey[after.weight as keyof typeof weightKey];
        return {
          text: t("webTasks.historyWeight", {
            weight: key ? t(key) : String(after.weight ?? ""),
          }),
        };
      }
      if (changed.includes("title"))
        return {
          text: t("webTasks.historyTitleChanged"),
          detail: excerpt(after.title, 96, language),
        };
      if (changed.includes("body"))
        return { text: t("webTasks.historyBodyChanged") };
      if (changed.includes("projectId"))
        return { text: t("webTasks.historyProjectChanged") };
      if (changed.includes("dueOn"))
        return {
          text: str(after.dueOn)
            ? t("webTasks.historyDue", {
                date: formatLongDate(language, str(after.dueOn)),
              })
            : t("webTasks.historyDueCleared"),
        };
      if (changed.includes("options"))
        return { text: t("webTasks.historyOptionsChanged") };
      return { text: t("webTasks.historyDetailsChanged") };
    }
    case "task.block":
      return {
        text: t("webTasks.historyBlocked"),
        detail: excerpt(after.blocker, 96, language),
      };
    case "task.unblock":
      return { text: t("webTasks.historyUnblocked") };
    case "task.answer":
      return {
        text: t("webTasks.historyAnswered"),
        detail: excerpt(after.answer, 96, language),
      };
    case "task.link":
      return { text: t("webTasks.historyLinked") };
    case "task.unlink":
      return { text: t("webTasks.historyUnlinked") };
    case "task.extend":
      return { text: t("webTasks.historyExtended") };
    case "task.restore":
      return { text: t("webTasks.historyRestored") };
    case "comment.add":
      return {
        text: t("webTasks.historyCommented"),
        detail: excerpt(after.body, 96, language),
      };
    case "suggestion.apply":
      return { text: t("webTasks.historySuggestionApplied") };
    case "suggestion.dismiss":
      return { text: t("webTasks.historySuggestionDismissed") };
    case "run.start":
      return { text: t("webTasks.historyRunStarted") };
    case "run.heartbeat":
      return { text: t("webTasks.historyRunHeartbeat") };
    case "run.finish":
      return {
        text: t("webTasks.historyRunFinished"),
        detail:
          excerpt(after.evidence, 96, language) ??
          (Array.isArray(after.bullets)
            ? excerpt(after.bullets[0], 96, language)
            : undefined),
      };
    case "run.cancel":
      return { text: t("webTasks.historyRunCancelled") };
    case "history.revert":
      return { text: t("webTasks.historyReverted") };
    case "sweep":
      return { text: t("webTasks.historySweep") };
    default:
      return { text: event.op };
  }
}

/** The audit trail of a task, collapsed by default, with revert per entry. */
export function History({
  num,
  readOnly = false,
}: {
  num: number;
  readOnly?: boolean;
}) {
  const t = useT();
  const language = useLanguage();
  const [open, setOpen] = useState(false);
  const { data } = useQuery({
    ...opQuery("history.list", { task: num, limit: 50 }),
    enabled: open,
  });
  const actors = useActors();
  const projects = useProjects();
  const lookup = {
    actor: (id: unknown) =>
      typeof id === "string" ? actors.byId.get(id) : undefined,
    project: (id: unknown) =>
      typeof id === "string" ? projects.byId.get(id) : undefined,
  };
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const toggle = (id: string) =>
    setExpanded((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const client = useQueryClient();
  const revert = useMutation({
    mutationFn: (id: string) => op("history.revert", { id }),
    onSuccess: () => toast(t("webTasks.undone")),
    onError: (error) => toast.error(errorText(error, language)),
    onSettled: () => client.invalidateQueries({ queryKey: ["op"] }),
  });
  const events = data ?? [];
  const reverted = new Set(events.map((e) => e.revertsId).filter(Boolean));
  return (
    <section aria-label={t("nav.history")}>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="press -mx-2 flex items-center gap-1.5 rounded-control px-2 py-1 text-meta font-semibold text-text-2 outline-none hover-fine:text-text focus-visible:outline-solid max-sm:min-h-11 pointer-coarse:min-h-11"
      >
        <IconChevron
          size={12}
          className={cx(
            "transition-transform duration-150",
            open && "rotate-90",
          )}
        />
        {t("nav.history")}
      </button>
      {open && (
        <ol className="mt-2 flex flex-col">
          {events.length === 0 && data && (
            <li className="py-1 text-meta text-text-3">
              {t("webTasks.historyEmpty")}
            </li>
          )}
          {events.map((event) => {
            const actor = event.actorId
              ? actors.byId.get(event.actorId)
              : undefined;
            const canRevert =
              event.op !== "history.revert" && !reverted.has(event.id);
            const change = fieldChange(event, lookup, language);
            const isOpen = expanded.has(event.id);
            const summary = describeTaskEvent(event, actors.byId, language);
            const owner =
              event.forOwnerId && actors.byId.get(event.forOwnerId)?.name;
            const delegation =
              event.forOwnerId &&
              (owner
                ? t("taskHandover.forOwner", { owner })
                : t("taskHandover.forOwnPerson"));
            const line = (
              <>
                <span className="block">
                  {actor ? (
                    <ActorName actor={actor} className="mr-1 text-text" />
                  ) : (
                    <span className="mr-1 text-text">
                      {t("webTasks.system")}
                    </span>
                  )}
                  {event.forOwnerId && event.op === "task.stand"
                    ? t("taskHandover.updatedStand")
                    : summary.text}
                  {delegation && ` · ${delegation}`}
                  {viaLabel[event.via] && (
                    <span className="ml-1.5 rounded-[4px] border border-line px-1 font-mono text-[10px] text-text-3">
                      {viaLabel[event.via]}
                    </span>
                  )}
                </span>
                {summary.detail && (
                  <span className="mt-0.5 block line-clamp-2 text-[12px] text-text-3">
                    {summary.detail}
                  </span>
                )}
              </>
            );
            return (
              <li key={event.id} className="group rounded-control text-meta">
                <div className="flex min-h-8 items-start gap-2 py-1">
                  {change ? (
                    <button
                      type="button"
                      aria-expanded={isOpen}
                      onClick={() => toggle(event.id)}
                      className="min-w-0 flex-1 rounded-[4px] text-left text-text-2 outline-none transition-colors duration-150 hover-fine:text-text focus-visible:outline-solid max-sm:py-1 pointer-coarse:py-1"
                    >
                      {line}
                    </button>
                  ) : (
                    <span className="min-w-0 flex-1 text-text-2">{line}</span>
                  )}
                  <time
                    dateTime={event.at}
                    className="mt-0.5 shrink-0 text-[12px] text-text-3"
                  >
                    {timeAgo(event.at, undefined, language)}
                  </time>
                  {!readOnly && canRevert && (
                    <Button
                      variant="ghost"
                      size="sm"
                      square
                      aria-label={t("webTasks.undoChange")}
                      title={t("webTasks.undoChange")}
                      disabled={revert.isPending}
                      onClick={() => revert.mutate(event.id)}
                      className="-my-1 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 max-sm:size-11 max-sm:opacity-100 pointer-coarse:size-11 pointer-coarse:opacity-100"
                      icon={<IconUndo size={14} />}
                    />
                  )}
                </div>
                {change && isOpen && (
                  <ChangeDetail change={change} className="pb-2" />
                )}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
