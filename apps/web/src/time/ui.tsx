import type { ReactNode } from "react";
import { useT } from "../i18n";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { IconChevron } from "../ui/icons";

export function TimeSection({
  title,
  children,
  action,
  className,
}: {
  title?: string;
  children: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <section
      className={cx(
        "glass-tile min-w-0 rounded-panel border border-line p-4 sm:p-5",
        className,
      )}
    >
      {(title || action) && (
        <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
          {title && <h2 className="text-title font-semibold">{title}</h2>}
          {action}
        </div>
      )}
      {children}
    </section>
  );
}
export function PeriodNav({
  label,
  onBack,
  onNext,
  onToday,
  todayLabel,
}: {
  label: string;
  onBack: () => void;
  onNext: () => void;
  onToday?: () => void;
  todayLabel?: string;
}) {
  const t = useT();
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1">
      <Button
        size="sm"
        variant="ghost"
        square
        aria-label={t("webTime.zurueck")}
        icon={<IconChevron className="rotate-180" size={16} />}
        onClick={onBack}
      />
      <span className="px-1 text-[14px] font-semibold text-text">{label}</span>
      <Button
        size="sm"
        variant="ghost"
        square
        aria-label={t("webTime.weiter")}
        icon={<IconChevron size={16} />}
        onClick={onNext}
      />
      {onToday && (
        <Button size="sm" variant="ghost" onClick={onToday}>
          {todayLabel ?? t("dates.today")}
        </Button>
      )}
    </div>
  );
}
export function CapacityBar({
  seconds,
  capacity,
}: {
  seconds: number;
  capacity: number;
}) {
  const t = useT();
  const ratio = capacity ? Math.min(1, seconds / capacity) : 0;
  return (
    <div
      className="h-1.5 overflow-hidden rounded-full bg-fill-3"
      role="progressbar"
      aria-label={t("webTime.zeitImVerhaeltnisZur")}
      aria-valuenow={Math.round(100 * ratio)}
      aria-valuemin={0}
      aria-valuemax={100}
    >
      <div
        className="h-full rounded-full bg-strom"
        style={{ width: `${100 * ratio}%` }}
      />
    </div>
  );
}
export function Quiet({ children }: { children: ReactNode }) {
  return <p className="py-4 text-meta text-text-2">{children}</p>;
}
