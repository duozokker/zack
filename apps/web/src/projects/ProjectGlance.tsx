import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useFormat, useT } from "../i18n";
import { ideaId } from "../ideas/model";
import { useIdeas } from "../ideas/queries";
import { opQuery } from "../lib/api";
import type { Project } from "../tasks/model";
import { useTimeSettings } from "../time/actions";
import { duration, localDate } from "../time/model";
import { ProjectForm } from "../time/TimeSettings";
import { CapacityBar } from "../time/ui";
import { Dialog } from "../ui/Dialog";

/**
 * The project's time settings (client, billing default, budget). Reached from
 * the budget line when there is one and from the project's ⋯ menu always, so
 * a project without time or budget can still get its first one.
 */
export function ProjectTimeDialog({
  project,
  open,
  onOpenChange,
}: {
  project: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={t("webProjects.timeSettingsTitle")}
    >
      {open && (
        <div className="p-5">
          <ProjectForm project={project} onDone={() => onOpenChange(false)} />
        </div>
      )}
    </Dialog>
  );
}

/**
 * Time and budget of a project in one quiet line under the status, with a
 * thin bar when a budget is set. Nothing is shown for a project without
 * tracked time and without a budget, and money only for projects that are
 * billed (an internal product has no price to show). A click opens the
 * project's time settings.
 */
export function ProjectBudget({ project }: { project: Project }) {
  const t = useT();
  const format = useFormat();
  const { zone } = useTimeSettings();
  const [open, setOpen] = useState(false);
  const time = useQuery(
    opQuery("time.report", {
      from: "2000-01-01",
      to: localDate(new Date(), zone),
      projects: [project.slug],
      groupBy: ["project"],
      finishedOnly: true,
    }),
  ).data;
  const seconds = time?.totals.seconds ?? 0;
  const budget = project.budgetMinutes;
  const cents = time?.totals.amountCents;
  const showMoney = cents !== undefined && (project.billable || cents !== 0);
  if (!seconds && budget == null) return null;
  return (
    <>
      <button
        type="button"
        data-own-enter
        onClick={() => setOpen(true)}
        title={t("webProjects.timeSettingsHint")}
        className="press group relative mt-2 block w-full rounded-[12px] px-1 py-1.5 text-left outline-none focus-visible:outline-solid pointer-coarse:min-h-11"
      >
        <span className="tabular flex flex-wrap items-baseline gap-x-3 text-meta text-text-2 group-hover-fine:text-text">
          <span className="flex items-baseline gap-1.5">
            <span className="text-text-3">{t("nav.time")}</span>
            <span className="font-mono text-text">{duration(seconds)}</span>
            {budget != null && (
              <span className="font-mono">
                {t("webProjects.ofBudgetHours", {
                  duration: duration(budget * 60),
                })}
              </span>
            )}
          </span>
          {showMoney && (
            <span className="font-mono">
              {format.money(cents, time?.totals.currency)}
            </span>
          )}
        </span>
        {budget != null && (
          <span className="mt-1.5 block max-w-sm">
            <CapacityBar seconds={seconds} capacity={budget * 60} />
          </span>
        )}
      </button>
      <ProjectTimeDialog project={project} open={open} onOpenChange={setOpen} />
    </>
  );
}

/** Where the project came from, if it began as an idea: one line each. */
export function ProjectOrigin({ slug }: { slug: string }) {
  const t = useT();
  const { data: ideas = [] } = useIdeas({ project: slug });
  if (!ideas.length) return null;
  return (
    <p
      data-own-enter
      className="mt-1 flex min-w-0 flex-col gap-x-3 px-1 text-meta text-text-3"
    >
      {ideas.map((idea) => (
        <Link
          key={idea.id}
          to="/ideen/$ref"
          params={{ ref: ideaId(idea.num) }}
          className="inline-flex min-w-0 max-w-full items-center gap-1.5 rounded-[6px] outline-none hover-fine:text-text focus-visible:outline-solid pointer-coarse:min-h-11"
        >
          <span className="shrink-0 whitespace-nowrap">
            {t("webProjects.fromIdea")}
          </span>
          <span className="shrink-0 font-mono">{ideaId(idea.num)}</span>
          <span className="min-w-0 max-w-[40ch] truncate text-text-2">
            {idea.title}
          </span>
        </Link>
      ))}
    </p>
  );
}
