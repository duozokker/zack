import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useId, useState } from "react";
import { type PlainKey, useFormat, useT } from "../i18n";
import { errorText, op, opQuery } from "../lib/api";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { FieldMessage, Input } from "../ui/Input";
import { toast } from "../ui/Toast";

const usageQuery = opQuery("ai.settings", {});
const dollars = {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 2,
} as const;

const tierLabelKey: Record<string, PlainKey> = {
  fast: "serverAi.tierFast",
  balanced: "serverAi.tierBalanced",
  deep: "serverAi.tierDeep",
};

const jobLabelKey: Record<string, PlainKey> = {
  "source.extract": "serverAi.jobSourceExtract",
  "source.voice": "serverAi.jobSourceVoice",
  "agent.chat": "serverAi.jobAgentChat",
  "agent.authorize": "serverAi.jobAgentAuthorize",
  "memory.stand": "serverAi.jobMemoryStand",
  "memory.merge": "serverAi.jobMemoryMerge",
  "memory.check": "serverAi.jobMemoryCheck",
  "memory.playbook": "serverAi.jobMemoryPlaybook",
  "memory.intake": "serverAi.jobMemoryIntake",
  "meeting.summary": "serverAi.jobMeetingSummary",
  "meeting.extract": "serverAi.jobMeetingExtract",
  "meeting.match": "serverAi.jobMeetingMatch",
  "meeting.briefing": "serverAi.jobMeetingBriefing",
};

const problemLabelKey: Record<string, PlainKey> = {
  budget: "serverErrors.aiBudget",
  no_key: "serverErrors.aiNoKey",
  invalid_key: "serverErrors.aiInvalidKey",
  no_credit: "serverErrors.aiNoCredit",
  outage: "serverErrors.aiOutage",
  no_model: "serverErrors.aiNoModel",
  refused: "serverErrors.aiRefused",
  invalid_output: "serverErrors.aiInvalidOutput",
  failed: "serverErrors.aiFailed",
};

/**
 * Background AI on the Agents page, for the owner only (the page gates it):
 * this month's spend, the model per tier, the budget.
 */
export function BackgroundAi() {
  const t = useT();
  const format = useFormat();
  const money = (usd: number) => format.number(usd, dollars);
  const budgetId = useId();
  const errorId = useId();
  const client = useQueryClient();
  const usage = useQuery(usageQuery);
  const [budget, setBudget] = useState<string | null>(null);
  const save = useMutation({
    mutationFn: (budgetUsd: number) => op("ai.settings", { budgetUsd }),
    onSuccess: (next) => {
      client.setQueryData(usageQuery.queryKey, next);
      setBudget(null);
      toast(t("webAgents.budgetSaved"));
    },
  });
  const data = usage.data;
  if (!data) return null;
  const share = data.budgetUsd
    ? Math.min(1, data.spentUsd / data.budgetUsd)
    : 1;
  const used = data.jobs.filter((job) => job.calls > 0);
  const value = budget ?? String(data.budgetUsd);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const amount = Number(value.replace(",", "."));
    if (Number.isFinite(amount) && amount >= 0) save.mutate(amount);
  };

  return (
    <div className="glass-tile flex flex-col gap-3 rounded-[18px] px-4 py-3">
      <div className="flex flex-col gap-1.5">
        <p className="tabular text-body text-text">
          {t("webAgents.spending", {
            spent: money(data.spentUsd),
            budget: money(data.budgetUsd),
          })}{" "}
          <span className="text-text-2">{t("webAgents.thisMonth")}</span>
        </p>
        <div className="well h-1.5 overflow-hidden rounded-full">
          <div
            className={cx(
              "h-full rounded-full",
              data.state === "stopped"
                ? "bg-glut"
                : data.state === "soft"
                  ? "bg-bernstein"
                  : "bg-strom",
            )}
            style={{ width: `${Math.max(2, share * 100)}%` }}
          />
        </div>
        {data.problem && (
          <p role="status" className="text-meta text-glut">
            {data.problemCode && problemLabelKey[data.problemCode]
              ? t(problemLabelKey[data.problemCode])
              : data.problem}
          </p>
        )}
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-meta">
        {data.tiers.map((tier) => (
          <div key={tier.tier} className="contents">
            <dt className="text-text-2">
              {tierLabelKey[tier.tier]
                ? t(tierLabelKey[tier.tier])
                : tier.label}
            </dt>
            <dd className="min-w-0 truncate text-text">
              {tier.name}
              {tier.override && (
                <span className="text-text-3">
                  {" · "}
                  {t("webAgents.pinned")}
                </span>
              )}
            </dd>
          </div>
        ))}
      </dl>
      {used.length > 0 && (
        <ul className="flex flex-col gap-0.5 text-meta">
          {used.map((job) => (
            <li key={job.job} className="flex gap-3">
              <span className="min-w-0 flex-1 truncate text-text-2">
                {jobLabelKey[job.job] ? t(jobLabelKey[job.job]) : job.label}
              </span>
              <span className="tabular text-text">{money(job.spentUsd)}</span>
            </li>
          ))}
        </ul>
      )}
      <form onSubmit={submit} className="flex flex-col gap-1.5">
        <label htmlFor={budgetId} className="text-meta font-medium text-text-2">
          {t("webAgents.monthlyBudget")}
        </label>
        <div className="flex gap-2">
          <Input
            id={budgetId}
            inputMode="decimal"
            value={value}
            aria-invalid={save.isError ? true : undefined}
            aria-describedby={save.isError ? errorId : undefined}
            onChange={(event) => setBudget(event.target.value)}
            className="tabular min-w-0 flex-1"
          />
          <Button
            type="submit"
            variant="secondary"
            disabled={budget === null || save.isPending}
          >
            {t("webAgents.save")}
          </Button>
        </div>
        <p className="text-[12px] text-text-3">
          {t("webAgents.exhaustedHelp")}
        </p>
        <FieldMessage id={errorId}>
          {save.isError ? errorText(save.error) : null}
        </FieldMessage>
      </form>
    </div>
  );
}
