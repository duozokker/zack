import type { ReactNode } from "react";
import { Wordmark } from "../ui/Wordmark";

/** The sign-in page's frame: the mark over one sheet of glass. */
export function AccessPage({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <main className="relative grid min-h-dvh place-items-center overflow-hidden px-4 pt-[calc(var(--safe-top)+24px)] pb-[calc(var(--safe-bottom)+24px)]">
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 [background:var(--vignette)]"
      />
      <div className="relative flex w-full max-w-[420px] flex-col items-center">
        <Wordmark
          height={52}
          className="mb-10 max-sm:mb-8 max-sm:h-11 max-sm:w-auto"
        />
        <section className="glass-sheet rim relative flex w-full flex-col rounded-[30px] p-8 max-sm:p-6">
          <h1 className="text-[26px] leading-[31px] font-semibold tracking-[-0.025em]">
            {title}
          </h1>
          {children}
        </section>
      </div>
    </main>
  );
}
