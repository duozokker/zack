import {
  type ComponentProps,
  cloneElement,
  type ReactElement,
  type ReactNode,
  useId,
} from "react";
import { useLanguage, useT } from "../i18n";
import { cx } from "../ui/cx";
import { field } from "../ui/Input";
import { type Asset, assetState, category, number } from "./model";

export function Heading({
  children,
  action,
}: {
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="asse-heading">
      <h2>{children}</h2>
      {action}
    </div>
  );
}

export function Field({
  label,
  children,
}: {
  label: string;
  children: ReactElement<{ id?: string }>;
}) {
  const id = useId();
  return (
    <div className="grid min-w-0 gap-1.5 text-meta font-medium text-text-2">
      <label htmlFor={id}>{label}</label>
      {cloneElement(children, { id })}
    </div>
  );
}

export function Select({ className, ...props }: ComponentProps<"select">) {
  return (
    <select
      {...props}
      className={cx(field, "select-field h-11 min-w-0", className)}
    />
  );
}

export function AgentMark({ children = "Agent" }: { children?: ReactNode }) {
  return (
    <span className="asse-agent">
      <span aria-hidden="true" />
      {children}
    </span>
  );
}

export function AssetLabel({
  asset,
}: {
  asset: Pick<Asset, "kind" | "status">;
}) {
  const t = useT();
  return (
    <span className="asse-state">
      <span data-state={asset.status} aria-hidden="true" />
      {asset.status ? t(assetState[asset.status]) : t(category[asset.kind])}
    </span>
  );
}

export function Rating({ label, value }: { label: string; value: number }) {
  const t = useT();
  return (
    <span className="asse-rating" title={t("webAsse.von5", { label, value })}>
      <span className="sr-only">
        {label} {t("webAsse.von52", { value })}
      </span>
      {[1, 2, 3, 4, 5].map((step) => (
        <i key={step} data-filled={step <= value} aria-hidden="true" />
      ))}
    </span>
  );
}

export function Sparkline({ values }: { values: number[] }) {
  if (values.length < 2) return null;
  const min = Math.min(...values);
  const max = Math.max(...values);
  const points = values.map(
    (value, i) =>
      `${3 + (i * 87) / (values.length - 1)},${max === min ? 17 : 30 - (26 * (value - min)) / (max - min)}`,
  );
  return (
    <svg viewBox="0 0 94 34" className="asse-sparkline" aria-hidden="true">
      <polyline
        points={points.join(" ")}
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinejoin="round"
        strokeLinecap="round"
      />
    </svg>
  );
}

export function Trend({ value }: { value: number | null }) {
  const language = useLanguage();
  const t = useT();
  if (value === null) return null;
  return (
    <span
      className="asse-trend"
      title={t("webAsse.veraenderungZumVorherigenWert")}
    >
      {value > 0 ? "+" : ""}
      {number(value, language)}
    </span>
  );
}
