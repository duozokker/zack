import { Link } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { type KeyboardEvent, useState } from "react";
import { useT } from "../../i18n";
import { IconClose, IconPlus } from "../../ui/icons";
import { useTaskActions } from "../actions";
import type { TaskCard } from "../model";

/**
 * Free tags on a task: each links to the Alle list filtered by it, × removes
 * it, "Tag" adds one. Agents and the CLI set them too.
 */
export function TaskTags({
  task,
  readOnly = false,
  adding: controlledAdding,
  onAddingChange,
  hideAddButton = false,
}: {
  task: TaskCard;
  readOnly?: boolean;
  adding?: boolean;
  onAddingChange?: (open: boolean) => void;
  /** Hide the standalone "+ Tag" trigger when the parent provides a unified "+". */
  hideAddButton?: boolean;
}) {
  const t = useT();
  const actions = useTaskActions();
  const [localAdding, setLocalAdding] = useState(false);
  const adding = controlledAdding ?? localAdding;
  const setAdding = onAddingChange ?? setLocalAdding;
  const [draft, setDraft] = useState("");
  const tags = task.tags ?? [];
  const save = (next: string[]) =>
    void actions.update(
      task,
      { tags: next },
      { undoLabel: t("webTasks.tagsChanged") },
    );
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      setAdding(false);
      setDraft("");
    }
    if (event.key !== "Enter") return;
    event.preventDefault();
    const tag = draft.trim();
    if (tag && !tags.includes(tag)) save([...tags, tag]);
    setDraft("");
    setAdding(false);
  };
  if (tags.length === 0 && !adding && (readOnly || hideAddButton)) return null;
  return (
    <>
      {tags.map((tag) => (
        <span
          key={tag}
          className="group/tag inline-flex h-[30px] items-center rounded-full bg-fill-1 pl-2.5 text-meta text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)] max-sm:h-11 max-sm:pl-3.5 max-sm:text-body pointer-coarse:h-11"
        >
          <Link
            to="/alle"
            search={{ tag }}
            className="max-w-48 truncate rounded-[4px] max-sm:leading-[44px] pointer-coarse:leading-[44px] outline-none hover-fine:text-text focus-visible:outline-solid"
            title={t("webTasks.allTasksWithTag", { tag })}
          >
            #{tag}
          </Link>
          {readOnly ? (
            <span className="w-2.5" />
          ) : (
            <button
              type="button"
              aria-label={t("webTasks.removeTag", { tag })}
              onClick={() => save(tags.filter((t) => t !== tag))}
              className="grid size-7 place-items-center rounded-full text-text-3 outline-none transition-opacity duration-150 hover-fine:text-text focus-visible:outline-solid focus-visible:opacity-100 pointer-fine:opacity-0 pointer-fine:group-hover/tag:opacity-100 max-sm:size-11 pointer-coarse:size-11"
            >
              <IconClose size={12} />
            </button>
          )}
        </span>
      ))}
      {!readOnly &&
        (adding ? (
          <input
            // biome-ignore lint/a11y/noAutofocus: opened on purpose by the user
            autoFocus
            aria-label={t("webTasks.newTag")}
            value={draft}
            maxLength={fieldLimits.taskTag}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={onKeyDown}
            onBlur={() => {
              setAdding(false);
              setDraft("");
            }}
            placeholder={t("webTasks.tagPlaceholder")}
            className="h-[30px] w-36 rounded-full bg-fill-1 px-2.5 text-meta text-text shadow-[inset_0_0_0_1px_var(--color-line-strong)] outline-none placeholder:text-text-3 max-sm:h-11 max-sm:text-body pointer-coarse:h-11"
          />
        ) : !hideAddButton ? (
          <button
            type="button"
            onClick={() => setAdding(true)}
            className="flex h-[30px] items-center gap-1 rounded-full px-2 text-meta text-text-3 outline-none hover-fine:text-text focus-visible:outline-solid max-sm:h-11 max-sm:px-3 pointer-coarse:h-11 pointer-coarse:px-3"
          >
            <IconPlus size={12} />
            {t("webTasks.tagLabel")}
          </button>
        ) : null)}
    </>
  );
}
