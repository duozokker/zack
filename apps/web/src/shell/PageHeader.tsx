import type { ReactNode } from "react";
import { useT } from "../i18n";
import { cx } from "../ui/cx";

/**
 * Page title (46 px, lit from above) with an optional quiet meta line, an
 * `aside` at the right end of that line (the day blocks on Heute), actions
 * at the top right and an optional `tabs` row (`ui/PageTabs`) below. Sits at
 * the top of the page column; every destination uses it, so the title's
 * left edge and baseline never move.
 */
export function PageHeader({
  title,
  meta,
  aside,
  actions,
  tabs,
  className,
}: {
  title: ReactNode;
  meta?: ReactNode;
  aside?: ReactNode;
  actions?: ReactNode;
  tabs?: ReactNode;
  className?: string;
}) {
  return (
    <header className={cx("pt-[30px] pb-5 max-md:pt-5 max-md:pb-4", className)}>
      <div className="flex flex-wrap items-start gap-x-4 gap-y-2">
        <h1 className="text-lit min-w-0 flex-[1_1_auto] pb-1 hyphens-auto [overflow-wrap:anywhere] text-page font-semibold max-md:text-[42px] max-md:leading-[46px]">
          {title}
        </h1>
        {actions && (
          <div className="flex shrink-0 items-center gap-2 pt-2 max-md:pt-1.5">
            {actions}
          </div>
        )}
      </div>
      {(meta || aside) && (
        <div className="mt-1 flex flex-wrap items-center justify-between gap-x-6 gap-y-3 text-body text-text-2 max-md:text-lede">
          {meta && <p className="min-w-0">{meta}</p>}
          {aside}
        </div>
      )}
      {tabs && <div className="mt-4">{tabs}</div>}
    </header>
  );
}

/**
 * The page column. Every destination starts at the same left edge: the one
 * of the centred 824 px column. A `wide` page (boards, tables, the team)
 * keeps that edge and grows to the right, up to 1264 px, so its title does
 * not jump when you switch pages.
 */
export function PageColumn({
  children,
  wide = false,
  className,
}: {
  children: ReactNode;
  wide?: boolean;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "px-[22px] pb-32 sm:px-8",
        wide
          ? "ml-[max(0px,calc((100%-824px)/2))] max-w-[1264px]"
          : "mx-auto w-full max-w-[824px]",
        className,
      )}
    >
      {children}
    </div>
  );
}

/** One-line page for destinations that are built next. */
export function PlaceholderPage({ title }: { title: string }) {
  const t = useT();
  return (
    <PageColumn>
      <PageHeader title={title} />
      <p className="text-body text-text-2">{t("shell.comingSoon")}</p>
    </PageColumn>
  );
}
