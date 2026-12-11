import {
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { Command } from "cmdk";
import { useDeferredValue, useState } from "react";
import { useLanguage, useT } from "../../i18n";
import { errorText, op, opKey, opQuery } from "../../lib/api";
import { useOpenTask } from "../../shell/shell-state";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { IconClose, IconLink, IconPlus } from "../../ui/icons";
import { toast } from "../../ui/Toast";
import { type TaskDetail, taskId } from "../model";
import { taskQuery } from "../queries";

type Kind = "relates" | "blocks";

/** Linked tasks with their direction, plus a search to add a link. */
export function Links({
  task,
  adding: controlledAdding,
  onAddingChange,
  hideEmptyButton = false,
}: {
  task: TaskDetail;
  adding?: boolean;
  onAddingChange?: (open: boolean) => void;
  /** Hide the empty-state trigger when the panel exposes a single unified "+". */
  hideEmptyButton?: boolean;
}) {
  const t = useT();
  const language = useLanguage();
  const openTask = useOpenTask();
  const client = useQueryClient();
  const [localAdding, setLocalAdding] = useState(false);
  const adding = controlledAdding ?? localAdding;
  const setAdding = onAddingChange ?? setLocalAdding;
  const others = task.links.map((link) => ({
    ...link,
    other: link.from === task.num ? link.to : link.from,
    label:
      link.kind === "relates"
        ? t("webTasks.linkRelates")
        : link.from === task.num
          ? t("webTasks.linkBlocks")
          : t("webTasks.linkBlockedBy"),
  }));
  const linked = useQueries({
    queries: others.map((link) => ({
      ...taskQuery(link.other),
      staleTime: 60_000,
    })),
  });
  const change = useMutation({
    mutationFn: async ({
      to,
      kind,
      remove,
    }: {
      to: number;
      kind: Kind;
      remove?: boolean;
    }) => {
      if (remove) await op("task.unlink", { id: task.num, to, kind });
      else await op("task.link", { id: task.num, to, kind });
    },
    onError: (error) => toast.error(errorText(error, language)),
    onSettled: () =>
      client.invalidateQueries({
        queryKey: opKey("task.get", { id: task.num }),
      }),
  });

  // Stay silent until there is a link or the user asked to add one.
  if (others.length === 0 && !adding) {
    if (hideEmptyButton) return null;
    return (
      <div className="flex items-center">
        <button
          type="button"
          onClick={() => setAdding(true)}
          className="press -mx-2 flex min-h-9 items-center gap-1.5 rounded-control px-2 py-1 text-meta font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:text-text focus-visible:outline-solid max-sm:min-h-11 pointer-coarse:min-h-11"
        >
          <IconPlus size={14} />
          {t("webTasks.linkAction")}
        </button>
      </div>
    );
  }

  return (
    <section aria-labelledby="links-heading" className="flex flex-col gap-1.5">
      <div className="flex items-center">
        <h3 id="links-heading" className="text-meta font-semibold text-text-2">
          {t("webTasks.linkedHeading")}
        </h3>
        {!adding && (
          <Button
            variant="ghost"
            size="sm"
            className="ml-auto -mr-2 max-sm:h-11 pointer-coarse:h-11"
            icon={<IconPlus size={14} />}
            onClick={() => setAdding(true)}
          >
            {t("webTasks.linkAction")}
          </Button>
        )}
      </div>
      <ul className="flex flex-col">
        {others.map((link, index) => {
          const other = linked[index]?.data;
          return (
            <li
              key={link.id}
              className="group flex min-h-9 items-center gap-2 text-meta max-sm:min-h-11"
            >
              <IconLink size={14} className="shrink-0 text-text-3" />
              <span
                className={cx(
                  "shrink-0",
                  link.kind === "blocks" ? "text-warn" : "text-text-2",
                )}
              >
                {link.label}
              </span>
              <button
                type="button"
                onClick={() => openTask(link.other)}
                className="min-w-0 flex-1 truncate rounded-[4px] py-1 text-left text-text outline-none hover-fine:underline focus-visible:outline-solid"
              >
                <span className="mr-1.5 shrink-0 font-mono whitespace-nowrap text-[12px] text-text-3">
                  {taskId(link.other)}
                </span>
                {other?.title ?? ""}
              </button>
              <Button
                variant="ghost"
                size="sm"
                square
                aria-label={t("webTasks.removeLink")}
                className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 max-sm:size-11 max-sm:opacity-100 pointer-coarse:size-11 pointer-coarse:opacity-100"
                icon={<IconClose size={12} />}
                onClick={() =>
                  change.mutate({
                    to: link.other,
                    kind: link.kind,
                    remove: true,
                  })
                }
              />
            </li>
          );
        })}
      </ul>
      {adding && (
        <LinkSearch
          num={task.num}
          exclude={[task.num, ...others.map((l) => l.other)]}
          onCancel={() => setAdding(false)}
          onPick={(to, kind) => {
            setAdding(false);
            change.mutate({ to, kind });
          }}
        />
      )}
    </section>
  );
}

function LinkSearch({
  num,
  exclude,
  onPick,
  onCancel,
}: {
  /** The task the link starts from. */
  num: number;
  exclude: number[];
  onPick: (num: number, kind: Kind) => void;
  onCancel: () => void;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<Kind>("relates");
  const deferred = useDeferredValue(query.trim());
  const { data } = useQuery({
    ...opQuery("search", { query: deferred, limit: 8 }),
    enabled: deferred.length > 0,
  });
  const results = (data?.tasks ?? []).filter((t) => !exclude.includes(t.num));
  return (
    <Command
      shouldFilter={false}
      label={t("webTasks.linkSearchLabel")}
      className="rounded-card border border-line-strong bg-raised"
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          onCancel();
        }
      }}
    >
      <div className="flex items-center gap-2 border-b border-line pr-2">
        <Command.Input
          autoFocus
          value={query}
          onValueChange={setQuery}
          placeholder={t("webTasks.linkSearchPlaceholder")}
          className="h-10 min-w-0 flex-1 bg-transparent px-3 text-meta text-text outline-none placeholder:text-text-3"
        />
        <fieldset className="flex rounded-control bg-contrast/[0.04] p-0.5 text-[12px]">
          <legend className="sr-only">{t("webTasks.linkKindLegend")}</legend>
          {(["relates", "blocks"] as const).map((value) => (
            <button
              key={value}
              type="button"
              aria-pressed={kind === value}
              onClick={() => setKind(value)}
              className={cx(
                "rounded-[6px] px-2 py-1 outline-none focus-visible:outline-solid",
                kind === value ? "bg-contrast/[0.1] text-text" : "text-text-2",
              )}
            >
              {value === "relates"
                ? t("webTasks.linkRelates")
                : t("webTasks.taskBlocks", { taskId: taskId(num) })}
            </button>
          ))}
        </fieldset>
      </div>
      <Command.List className="max-h-56 overflow-y-auto p-1">
        {deferred && results.length === 0 && data && (
          <Command.Empty className="px-3 py-3 text-meta text-text-2">
            {t("webTasks.nothingFound")}
          </Command.Empty>
        )}
        {results.map((result) => (
          <Command.Item
            key={result.num}
            value={String(result.num)}
            onSelect={() => onPick(result.num, kind)}
            className="flex h-8 items-center gap-2 rounded-control px-2.5 text-meta text-text outline-none data-[selected=true]:bg-contrast/[0.07]"
          >
            <span className="shrink-0 font-mono whitespace-nowrap text-[12px] text-text-3">
              {taskId(result.num)}
            </span>
            <span className="truncate">{result.title}</span>
          </Command.Item>
        ))}
      </Command.List>
    </Command>
  );
}
