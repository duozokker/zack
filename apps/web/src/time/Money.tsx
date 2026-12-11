import { useQuery } from "@tanstack/react-query";
import { Fragment, type ReactNode } from "react";
import { useFormat, useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useProjects } from "../shell/data";
import { Bead } from "../ui/Bead";
import { cx } from "../ui/cx";
import { useTimeSettings } from "./actions";
import { decimal, money } from "./model";

const always = "2000-01-01";

/**
 * The number first: what is open per client, and how far each budget went.
 * The picked client opens in place, right under its row.
 */
export function Money({
  today,
  picked,
  pick,
  children,
}: {
  today: string;
  picked: string;
  pick: (client: string) => void;
  children?: ReactNode;
}) {
  const language = useLanguage();
  const t = useT();
  const { config } = useTimeSettings();
  const currency = config?.currency ?? "EUR";
  const open = useQuery(
    opQuery("time.report", {
      from: always,
      to: today,
      billable: true,
      invoiced: false,
      finishedOnly: true,
      groupBy: ["client"],
    }),
  ).data;
  const rows = [...(open?.rows ?? [])]
    .filter((row) => row.key)
    .sort((a, b) => (b.amountCents ?? 0) - (a.amountCents ?? 0));
  return (
    <div className="space-y-6">
      <section aria-label={t("webTime.offen")} className="space-y-3">
        <div className="px-1">
          <p className="text-meta text-text-2">
            {t("webTime.offenZurAbrechnung")}
          </p>
          <p className="text-[40px] leading-tight font-semibold tracking-[-0.02em] tabular-nums">
            {open
              ? money(open.totals.amountCents ?? 0, currency, language)
              : "…"}
          </p>
          {open && (
            <p className="text-meta text-text-2">
              {t("webTime.stdBei", {
                decimal: decimal(open.totals.roundedSeconds, language),
              })}{" "}
              {rows.length}{" "}
              {rows.length === 1 ? t("webTime.kunde") : t("webTime.kunden")}
            </p>
          )}
        </div>
        <div className="space-y-1">
          {rows.map((row) => (
            <Fragment key={row.key}>
              <button
                type="button"
                aria-pressed={picked === row.key}
                onClick={() => pick(picked === row.key ? "" : (row.key ?? ""))}
                className={cx(
                  "press flex min-h-14 w-full items-center gap-3 rounded-card px-4 py-2.5 text-left",
                  picked === row.key
                    ? "glass-lit"
                    : "glass-tile hover-fine:bg-fill-1",
                )}
              >
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-body font-semibold">
                    {row.label}
                  </span>
                  <span className="text-meta text-text-2">
                    {t("webTime.std6", {
                      decimal: decimal(row.roundedSeconds, language),
                    })}
                  </span>
                </span>
                <span className="shrink-0 text-lede font-semibold tabular-nums">
                  {money(row.amountCents ?? 0, currency, language)}
                </span>
              </button>
              {picked === row.key && (
                <div className="space-y-3 pt-1 pb-3">{children}</div>
              )}
            </Fragment>
          ))}
          {open && !rows.length && (
            <p className="px-1 py-2 text-meta text-text-2">
              {t("webTime.allesAbgerechnet")}
            </p>
          )}
        </div>
      </section>
      <Budgets today={today} />
    </div>
  );
}

/** Every budget, fullest first: hours and money, total or this month. */
function Budgets({ today }: { today: string }) {
  const { date } = useFormat();
  const language = useLanguage();
  const t = useT();
  const projects = useProjects();
  const items =
    useQuery(opQuery("time.budgets", { month: today.slice(0, 7) })).data
      ?.projects ?? [];
  if (!items.length) return null;
  const rows = items
    .map((item) => ({
      item,
      ratio: Math.max(item.hoursPercent ?? 0, item.moneyPercent ?? 0) / 100,
    }))
    .sort((a, b) => b.ratio - a.ratio);
  return (
    <section aria-label={t("webTime.budgets")} className="space-y-2">
      <h2 className="px-1 text-title font-semibold">{t("webTime.budgets")}</h2>
      <div className="space-y-1">
        {rows.map(({ item, ratio }) => (
          <div
            key={item.id}
            className={cx(
              "glass-tile rounded-card px-4 py-3",
              ratio >= 1 && "edge-glut",
            )}
          >
            <div className="flex items-baseline gap-3">
              <span className="flex min-w-0 flex-1 items-center gap-2">
                <Bead hue={projects.hue(item.slug)} />
                <span className="truncate text-body font-medium">
                  {item.name}
                </span>
                {item.clientName && !item.name.includes(item.clientName) && (
                  <span className="truncate text-meta text-text-3">
                    {item.clientName}
                  </span>
                )}
              </span>
              <span
                className={cx(
                  "shrink-0 font-mono text-body font-semibold tabular-nums",
                  ratio >= 1 ? "text-glut" : "text-text",
                )}
              >
                {Math.round(ratio * 100)} %
              </span>
            </div>
            <div className="mt-2 flex items-center gap-3">
              <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-fill-2">
                <span
                  className={cx(
                    "block h-full rounded-full",
                    ratio >= 1 ? "bg-glut" : "bg-strom",
                  )}
                  style={{ width: `${Math.min(100, ratio * 100)}%` }}
                />
              </span>
              <span className="shrink-0 font-mono text-meta tabular-nums text-text-2">
                {item.budgetMinutes != null &&
                  t("webTime.vonStd", {
                    decimal: decimal(item.usedSeconds, language),
                    decimal2: decimal(item.budgetMinutes * 60, language),
                  })}
                {item.budgetMinutes != null &&
                  item.budgetCents != null &&
                  " · "}
                {item.budgetCents != null &&
                  item.usedCents != null &&
                  t("webTime.usedBudget", {
                    used: money(item.usedCents, item.currency, language),
                    budget: money(item.budgetCents, item.currency, language),
                  })}
                {item.monthly &&
                  ` ${t("webTime.inMonth", { month: date(`${item.period}-01`, { month: "long", timeZone: "UTC" }) })}`}
              </span>
            </div>
          </div>
        ))}
      </div>
    </section>
  );
}
