import { useRef } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText } from "../lib/api";
import { useFocusBack, useInlineDraft } from "../lib/draft";
import { inputLimit } from "../lib/limits";
import { useActors, useMe } from "../shell/data";
import type { Project } from "../tasks/model";
import { ActorName } from "../ui/Avatar";
import { cx } from "../ui/cx";
import { FieldMessage } from "../ui/Input";
import { useProjectActions } from "./data";
import { ago, type Freshness, freshness } from "./time";

/** Text color per freshness: old information fades. */
export const fade: Record<Freshness, string> = {
  fresh: "text-text-2",
  aging: "text-text-2/75",
  stale: "text-text-3",
};

/**
 * The project status in one line, for lists: the text, who set it and how
 * old it is. Stale text dims and says "outdated"/"veraltet".
 */
export function StandSnippet({
  project,
  className,
}: {
  project: Project;
  className?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const actors = useActors();
  if (!project.statusText || !project.statusAt)
    return (
      <span className={cx("truncate text-meta text-text-3", className)}>
        {t("webProjects.writeStatusEllipsis")}
      </span>
    );
  const state = freshness(project.statusAt);
  const author = project.statusBy
    ? actors.byId.get(project.statusBy)
    : undefined;
  return (
    <span
      className={cx(
        "flex min-w-0 items-center gap-1.5 text-meta max-sm:line-clamp-2",
        fade[state],
        className,
      )}
    >
      <span className="min-w-0 truncate max-sm:whitespace-normal">
        {project.statusText}
      </span>
      <span aria-hidden="true" className="shrink-0 text-text-3 max-sm:px-1">
        ·
      </span>
      {author?.kind === "agent" && (
        <ActorName
          actor={author}
          className="shrink-0 text-text-3 max-sm:mr-1"
        />
      )}
      <time
        dateTime={project.statusAt}
        suppressHydrationWarning
        className={cx(
          "shrink-0 whitespace-nowrap",
          state === "fresh" ? "text-text-3" : "text-text-2",
        )}
      >
        {ago(project.statusAt, undefined, language)}
        {state === "stale" && t("webProjects.staleSuffix")}
      </time>
    </span>
  );
}

/**
 * The status line of a list row, written in place: click it, type, Enter
 * saves, Shift+Enter starts a new line, Esc leaves it as it was, leaving the
 * field saves too. No buttons, nothing opens, the row does not move. The
 * text stays in the field until the save is done, so what is typed while it
 * runs is never lost; a failed save keeps the text and says what to do.
 */
export function StandInline({
  project,
  tabIndex,
}: {
  project: Project;
  tabIndex?: number;
}) {
  const t = useT();
  const language = useLanguage();
  const actions = useProjectActions();
  const me = useMe();
  const stand = useInlineDraft({
    save: (text) => actions.setStatus(project, text, me.id),
    describe: (failure) =>
      t("webProjects.retryError", { error: errorText(failure, language) }),
  });

  const trigger = useRef<HTMLButtonElement>(null);
  useFocusBack(stand.draft !== null, trigger);

  if (stand.draft === null)
    return (
      <button
        ref={trigger}
        type="button"
        data-own-enter
        aria-label={t("webProjects.writeStatusFor", { name: project.name })}
        tabIndex={tabIndex}
        onClick={() => stand.open(project.statusText ?? "")}
        className="press relative z-10 -mx-1.5 block max-w-[calc(100%+12px)] rounded-[8px] px-1.5 text-left outline-none hover-fine:bg-fill-2 focus-visible:outline-solid pointer-coarse:min-h-11 pointer-coarse:py-2"
      >
        <StandSnippet project={project} />
      </button>
    );
  return (
    <div className="relative z-10">
      <textarea
        // biome-ignore lint/a11y/noAutofocus: opened on purpose to type
        autoFocus
        value={stand.draft}
        rows={Math.min(4, stand.draft.split("\n").length)}
        maxLength={inputLimit("status", me.kind)}
        aria-label={t("webProjects.statusFor", { name: project.name })}
        aria-invalid={stand.error ? true : undefined}
        aria-busy={stand.saving || undefined}
        placeholder={t("webProjects.statusPlaceholderShort")}
        onChange={(event) => stand.change(event.target.value)}
        onFocus={(event) => event.currentTarget.select()}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.shiftKey) {
            event.preventDefault();
            stand.submit();
          }
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            stand.cancel();
          }
        }}
        onBlur={stand.submit}
        className="well min-h-9 w-full resize-none rounded-[10px] px-2.5 py-1.5 text-meta text-text outline-none placeholder:text-text-3 focus:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_3px_rgb(111_157_255/0.22)] pointer-coarse:min-h-11 pointer-coarse:text-[16px]"
      />
      <FieldMessage>{stand.error}</FieldMessage>
    </div>
  );
}
