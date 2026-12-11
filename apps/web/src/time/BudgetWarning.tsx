import { useQuery } from "@tanstack/react-query";
import { type FormEvent, useId, useState } from "react";
import { type Translate, useFormat, useLanguage, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useMe } from "../shell/data";
import type { Project } from "../tasks/model";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input } from "../ui/Input";
import { useTimeSettings, useTimeWrite } from "./actions";
import { decimalInput, money } from "./model";

function monthLabel(
  period: string,
  t: Translate,
  date: ReturnType<typeof useFormat>["date"],
) {
  if (period === "total") return t("webTime.gesamt");
  const parsed = Date.parse(`${period}-01T00:00:00Z`);
  if (!Number.isFinite(parsed)) return period;
  return t("webTime.inMonth", {
    month: date(parsed, { month: "long", timeZone: "UTC" }),
  });
}

function _statusBarColor(status: "ok" | "warn75" | "warn90" | "over100") {
  if (status === "over100") return "bg-glut";
  if (status === "warn90") return "bg-bernstein";
  return "bg-strom";
}

function parseCents(raw: string, t: Translate) {
  if (!raw.trim()) return null;
  if (!/^\d+(?:[,.]\d{1,2})?$/.test(raw.trim())) {
    throw new Error(t("webTime.amountTwoDecimals"));
  }
  return Math.round(Number(raw.replace(",", ".")) * 100);
}

export function ProjectBudgetBadge({ project }: { project: Project }) {
  const language = useLanguage();
  const t = useT();
  const { date } = useFormat();
  const me = useMe();
  const [open, setOpen] = useState(false);
  const query = useQuery(opQuery("time.budgets", { project: project.slug }));
  const item = query.data?.projects[0];
  const hasBudget =
    project.budgetMinutes != null || project.budgetCents != null;
  return (
    <div className="mt-2 space-y-2 border-t border-line pt-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2 text-meta">
        <span className="text-text-2">
          {hasBudget && item ? (
            <>
              {item.monthly
                ? t("webTime.monatsbudget", {
                    monthLabel: monthLabel(item.period, t, date),
                  })
                : t("webTime.gesamtbudget")}
              {item.budgetCents != null && item.usedCents != null
                ? t("webTime.von2", {
                    money: money(item.usedCents, item.currency, language),
                    money2: money(item.budgetCents, item.currency, language),
                  })
                : ""}
              {item.hoursPercent != null
                ? ` · ${Math.round(item.hoursPercent)} %`
                : item.moneyPercent != null
                  ? ` · ${Math.round(item.moneyPercent)} %`
                  : ""}
            </>
          ) : (
            t("webTime.keinGeldOderMonatsbudget")
          )}
        </span>
        {me.role === "owner" && (
          <Button size="sm" variant="ghost" onClick={() => setOpen(true)}>
            {t("webTime.budgetBearbeiten")}
          </Button>
        )}
      </div>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title={t("webTime.budget", { name: project.name })}
      >
        {open && (
          <BudgetEditor project={project} onDone={() => setOpen(false)} />
        )}
      </Dialog>
    </div>
  );
}

function BudgetEditor({
  project,
  onDone,
}: {
  project: Project;
  onDone: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const { config } = useTimeSettings();
  const currency = config?.currency ?? "EUR";
  const [hours, setHours] = useState(
    project.budgetMinutes == null
      ? ""
      : decimalInput(project.budgetMinutes / 60, language),
  );
  const [amount, setAmount] = useState(
    project.budgetCents == null
      ? ""
      : decimalInput(project.budgetCents / 100, language),
  );
  const [monthly, setMonthly] = useState(project.budgetMonthly);
  const [error, setError] = useState("");
  const { write, busy } = useTimeWrite();
  const idHours = useId();
  const idAmount = useId();

  async function submit(event: FormEvent) {
    event.preventDefault();
    setError("");
    try {
      const cleanHours = hours.trim().replace(",", ".");
      if (cleanHours && !/^\d+(?:\.\d+)?$/.test(cleanHours)) {
        throw new Error(t("webTime.hoursBudgetNumber"));
      }
      await write(
        "project.update",
        {
          slug: project.slug,
          budgetMinutes: cleanHours
            ? Math.round(Number(cleanHours) * 60)
            : null,
          budgetCents: parseCents(amount, t),
          budgetMonthly: monthly,
        },
        t("webTime.projektbudgetGespeichert"),
      );
      onDone();
    } catch (err) {
      setError(errorText(err));
    }
  }

  return (
    <form className="space-y-3 p-5" onSubmit={(event) => void submit(event)}>
      <label htmlFor={idHours} className="time-field">
        {t("webTime.stundenbudgetStd")}
        <Input
          id={idHours}
          inputMode="decimal"
          placeholder={t("webTime.budgetHoursExample")}
          value={hours}
          onChange={(event) => setHours(event.target.value)}
        />
      </label>
      <label htmlFor={idAmount} className="time-field">
        {t("webTime.geldbudget", { currency })}
        <Input
          id={idAmount}
          inputMode="decimal"
          placeholder={t("webTime.budgetAmountExample")}
          value={amount}
          onChange={(event) => setAmount(event.target.value)}
        />
      </label>
      <label className="time-toggle">
        <input
          type="checkbox"
          checked={monthly}
          onChange={(event) => setMonthly(event.target.checked)}
        />{" "}
        {t("webTime.monatlichZuruecksetzenRetainer")}
      </label>
      <p className="text-[12px] text-text-3">
        {t("webTime.warnungenGehenEinmaligBei")}
      </p>
      <FieldMessage>{error}</FieldMessage>
      <div className="flex flex-wrap gap-2">
        <Button type="submit" variant="primary" disabled={busy}>
          {t("settings.save")}
        </Button>
        <Button type="button" variant="ghost" onClick={onDone}>
          {t("webTime.abbrechen")}
        </Button>
      </div>
    </form>
  );
}
