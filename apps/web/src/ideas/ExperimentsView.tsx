import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useLanguage, useT } from "../i18n";
import { useActors, useMe } from "../shell/data";
import { Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import { ConcludeExperimentDialog } from "./ConcludeExperimentDialog";
import {
  type ExperimentItem,
  formatShortDate,
  ideaId,
  outcomeLabel,
} from "./model";

export function ExperimentsView({
  experiments,
  onGoWand,
}: {
  experiments: ExperimentItem[];
  onGoWand: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const [concluding, setConcluding] = useState<ExperimentItem | null>(null);
  const actors = useActors();
  const me = useMe();

  const running = experiments.filter((e) => e.state === "laeuft");
  const finished = experiments.filter((e) => e.state === "beendet");

  if (experiments.length === 0) {
    return (
      <EmptyState
        action={
          <Button variant="primary" onClick={onGoWand}>
            {t("webIdeas.ideeAuswaehlen")}
          </Button>
        }
      >
        {t("webIdeas.hierLaufenAlleTests")}
      </EmptyState>
    );
  }

  return (
    <div className="flex flex-col gap-7">
      <section className="flex flex-col gap-3">
        <h2 className="text-eyebrow font-semibold tracking-wide text-text-3 uppercase">
          {t("webIdeas.laeuftGerade", { length: running.length })}
        </h2>
        {running.length === 0 ? (
          <p className="glass-tile rounded-card px-4 py-5 text-meta text-text-2">
            {t("webIdeas.aktuellLaeuftKeinExperiment")}
          </p>
        ) : (
          <div className="flex flex-col gap-3">
            {running.map((exp) => {
              const owner = exp.owner ? actors.byHandle.get(exp.owner) : null;
              const pct =
                exp.tasksTotal > 0
                  ? Math.round((exp.tasksDone / exp.tasksTotal) * 100)
                  : 0;
              const thresholdChanged =
                exp.initialThreshold && exp.initialThreshold !== exp.threshold;

              return (
                <article
                  key={exp.id}
                  className={cx(
                    "glass-tile relative flex flex-col gap-3 rounded-[18px] p-4 sm:p-5",
                    exp.isOverdue &&
                      "shadow-[inset_0_0_0_1px_rgb(255_111_74/0.4)]",
                  )}
                >
                  {exp.isOverdue && (
                    <span
                      aria-hidden="true"
                      className="edge-glut absolute top-4 bottom-4 left-0 w-[3px] rounded-full"
                    />
                  )}
                  <div className="flex flex-col gap-2.5 sm:flex-row sm:items-start sm:justify-between">
                    <div className="flex min-w-0 flex-1 flex-col gap-1">
                      <div className="flex flex-wrap items-center gap-2 text-meta">
                        <Link
                          to="/ideen/$ref"
                          params={{ ref: ideaId(exp.ideaNum) }}
                          className="inline-flex min-w-0 items-center gap-1.5 font-medium text-strom hover-fine:underline"
                        >
                          <span className="shrink-0 font-mono text-[12px]">
                            {ideaId(exp.ideaNum)}
                          </span>
                          <span className="truncate">{exp.ideaTitle}</span>
                        </Link>
                        {exp.playbookSlug && (
                          <Chip className="h-5 px-2 text-[11px]">
                            {exp.title}
                          </Chip>
                        )}
                      </div>
                      <p className="text-title font-semibold break-words text-text">
                        {exp.hypothesis}
                      </p>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-2">
                      {exp.daysLeft !== null && (
                        <Chip
                          tone={
                            exp.isOverdue
                              ? "danger"
                              : exp.daysLeft <= 2
                                ? "warn"
                                : "default"
                          }
                        >
                          {exp.isOverdue
                            ? t("webIdeas.ueberfaellig", {
                                abs: Math.abs(exp.daysLeft),
                              })
                            : exp.daysLeft === 0
                              ? t("webIdeas.heuteFaellig")
                              : t("webIdeas.daysLeft", { days: exp.daysLeft })}
                        </Chip>
                      )}
                      <Button
                        variant={exp.isOverdue ? "primary" : "secondary"}
                        size="sm"
                        onClick={() => setConcluding(exp)}
                      >
                        {t("webIdeas.auswerten")}
                      </Button>
                    </div>
                  </div>

                  <div className="grid grid-cols-1 gap-2 rounded-card bg-fill-1 px-3.5 py-2.5 text-meta sm:grid-cols-2">
                    <div>
                      <span className="text-text-3">
                        {t("webIdeas.messgroesse")}{" "}
                      </span>
                      <span className="text-text">{exp.metric}</span>
                    </div>
                    <div>
                      <span className="text-text-3">
                        {t("webIdeas.schwelle")}{" "}
                      </span>
                      <span className="text-text">{exp.threshold}</span>
                      {thresholdChanged && (
                        <span className="ml-1.5 text-[12px] text-bernstein">
                          {t("webIdeas.angepasstStart", {
                            initialThreshold: exp.initialThreshold ?? "",
                          })}
                        </span>
                      )}
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-3 text-meta text-text-2">
                    <div className="flex min-w-[160px] flex-1 items-center gap-2.5">
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-fill-2">
                        <div
                          className="h-full rounded-full bg-strom transition-[width] duration-200"
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                      <span className="tabular font-mono text-[12px] text-text-3">
                        {t("webIdeas.aufgaben", {
                          tasksDone: exp.tasksDone,
                          tasksTotal: exp.tasksTotal,
                        })}
                      </span>
                    </div>
                    {exp.dueOn && (
                      <span className="text-[12.5px] text-text-3">
                        {t("webIdeas.bis")}{" "}
                        {formatShortDate(exp.dueOn, language)}
                      </span>
                    )}
                    {owner && (
                      <span className="flex items-center gap-1.5">
                        <Avatar
                          actor={owner}
                          size="xs"
                          me={owner.handle === me.handle}
                        />
                        <span className="text-[12.5px] text-text-2">
                          {owner.name}
                        </span>
                      </span>
                    )}
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </section>

      {finished.length > 0 && (
        <section className="flex flex-col gap-3">
          <h2 className="text-eyebrow font-semibold tracking-wide text-text-3 uppercase">
            {t("webIdeas.kuerzlichBeendet", { length: finished.length })}
          </h2>
          <div className="flex flex-col gap-2.5">
            {finished.map((exp) => (
              <article
                key={exp.id}
                className="glass-tile flex flex-col gap-2 rounded-[16px] p-4"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <Link
                    to="/ideen/$ref"
                    params={{ ref: ideaId(exp.ideaNum) }}
                    className="inline-flex items-center gap-1.5 text-meta font-medium text-strom hover-fine:underline"
                  >
                    <span className="font-mono text-[12px]">
                      {ideaId(exp.ideaNum)}
                    </span>
                    <span>{exp.ideaTitle}</span>
                  </Link>
                  <span className="text-meta text-text-3">· {exp.title}</span>
                  {exp.outcome && (
                    <Chip
                      tone={
                        exp.outcome === "bestanden"
                          ? "ok"
                          : exp.outcome === "durchgefallen"
                            ? "danger"
                            : "warn"
                      }
                      className="ml-auto h-6"
                    >
                      {t(outcomeLabel[exp.outcome])}
                    </Chip>
                  )}
                </div>
                <p className="text-body font-medium text-text">
                  {t("webIdeas.ergebnis")} {exp.result}
                </p>
                {exp.learning && (
                  <p className="text-meta text-text-2">{exp.learning}</p>
                )}
                {exp.concludedAt && (
                  <span className="text-[12px] text-text-3">
                    {t("webIdeas.beendetAm")}{" "}
                    {formatShortDate(exp.concludedAt, language)}
                  </span>
                )}
              </article>
            ))}
          </div>
        </section>
      )}

      {concluding && (
        <ConcludeExperimentDialog
          open={Boolean(concluding)}
          onOpenChange={(open) => {
            if (!open) setConcluding(null);
          }}
          experiment={concluding}
        />
      )}
    </div>
  );
}
