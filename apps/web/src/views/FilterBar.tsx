import { useQuery } from "@tanstack/react-query";
import { compareText } from "@zack/i18n";
import { type ReactNode, useMemo, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useActors, useMe, useProjects } from "../shell/data";
import {
  priorityKey,
  statusKey,
  tierKey,
  weightFilterHintKey,
  weightKey,
} from "../tasks/labels";
import { type Priority, tiers, type Weight } from "../tasks/model";
import { cx } from "../ui/cx";
import { IconCheck, IconChevron } from "../ui/icons";
import { Menu, Popover } from "../ui/Menu";
import {
  type AlleSearch,
  NOBODY,
  type Origin,
  originKey,
  origins,
  type Sort,
  type StatusFilter,
  sortKey,
  sorts,
} from "./filters";

const chip =
  "press inline-flex h-8 shrink-0 items-center gap-1.5 rounded-full px-3 text-meta font-medium whitespace-nowrap outline-none transition-[background-color,box-shadow,color] duration-150 focus-visible:outline-solid max-sm:h-11 max-sm:px-3.5 max-sm:text-body pointer-coarse:h-11 pointer-coarse:px-3.5 pointer-coarse:text-body";
const chipIdle =
  "bg-fill-1 text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)] hover-fine:bg-fill-2 hover-fine:text-text data-[popup-open]:bg-fill-2 data-[popup-open]:text-text";
const chipOn =
  "bg-[rgb(111_157_255/0.2)] text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.55),inset_0_1px_0_rgb(255_255_255/0.14)]";
const select =
  "well select-field h-10 w-full rounded-[10px] px-3 text-body text-text outline-none focus-visible:outline-solid max-sm:h-11 max-sm:text-[16px] pointer-coarse:h-11";

const statusOptions: StatusFilter[] = [
  "todo",
  "doing",
  "review",
  "backlog",
  "draft",
  "done",
  "trash",
  "alle",
];

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: wraps the select it is given
    <label className="flex flex-col gap-1.5 text-meta font-medium text-text-2">
      {label}
      {children}
    </label>
  );
}

/** The keys of a search that count as "a filter is on" (not the order). */
const filterKeys = [
  "projekt",
  "ebene",
  "gewicht",
  "prio",
  "status",
  "tag",
  "urheber",
  "blockiert",
] as const satisfies readonly (keyof AlleSearch)[];

/**
 * One quiet row for every task list: "Meine" in one click, the order, and a
 * "Filter" button that holds the rest (who, what state, who made it, project,
 * weight, priority, tag). Three controls, always the same three.
 *
 * Used by /alle (the values live in the URL) and by a project's task list
 * (`showProject` off: the project is fixed). The caller keeps the values.
 */
export function FilterBar({
  search,
  onChange,
  showStatus,
  showProject = true,
  showSort = true,
}: {
  search: AlleSearch;
  onChange: (patch: Partial<AlleSearch>) => void;
  /** A view that shows statuses itself (board columns) hides the state choice. */
  showStatus: boolean;
  /** Off where the project is fixed (a project's own list). */
  showProject?: boolean;
  /** Off where the view sorts itself (table headers). */
  showSort?: boolean;
}) {
  const t = useT();
  const language = useLanguage();
  const actors = useActors();
  const me = useMe();
  const projects = useProjects();
  const [open, setOpen] = useState(false);
  const all = useQuery(opQuery("task.list", { limit: 500 })).data;
  const tags = useMemo(() => {
    const found = new Set(all?.flatMap((task) => task.tags) ?? []);
    if (search.tag) found.add(search.tag);
    return [...found].sort((a, b) => compareText(language, a, b));
  }, [all, language, search.tag]);

  const mine = search.wer === me.handle;
  const count =
    filterKeys.filter((key) => search[key] !== undefined).length +
    (search.wer && !mine ? 1 : 0);
  const order = search.ordnung ?? "prio";
  const reset = () =>
    onChange({
      wer: undefined,
      projekt: undefined,
      ebene: undefined,
      gewicht: undefined,
      prio: undefined,
      status: undefined,
      tag: undefined,
      urheber: undefined,
      blockiert: undefined,
      ordnung: undefined,
    });

  return (
    <div className="no-scrollbar -mx-[22px] flex items-center gap-2 overflow-x-auto px-[22px] py-1 sm:mx-0 sm:overflow-visible sm:px-0">
      <button
        type="button"
        aria-pressed={mine}
        onClick={() => onChange({ wer: mine ? undefined : me.handle })}
        className={cx(chip, mine ? chipOn : chipIdle)}
      >
        {t("webViews.mine")}
      </button>

      {showSort && (
        <Menu
          align="start"
          label={t("webViews.sortAria", { order: t(sortKey[order]) })}
          trigger={
            <button type="button" className={cx(chip, chipIdle, "pr-2.5")}>
              {t("webViews.sortBy", { order: t(sortKey[order]) })}
              <IconChevron
                size={12}
                className="shrink-0 rotate-90 opacity-60"
              />
            </button>
          }
          items={sorts.map((sort: Sort) => ({
            label: t(sortKey[sort]),
            icon: order === sort ? <IconCheck size={14} /> : undefined,
            onSelect: () =>
              onChange({ ordnung: sort === "prio" ? undefined : sort }),
          }))}
        />
      )}

      <Popover
        open={open}
        onOpenChange={setOpen}
        align="start"
        className="w-[min(320px,calc(100vw-32px))] p-4"
        trigger={
          <button
            type="button"
            className={cx(chip, count > 0 ? chipOn : chipIdle, "pr-2.5")}
          >
            {t("webViews.filter")}
            {count > 0 && (
              <span className="tabular rounded-full bg-fill-3 px-1.5 text-[12px]">
                {count}
              </span>
            )}
            <IconChevron size={12} className="shrink-0 rotate-90 opacity-60" />
          </button>
        }
      >
        <div className="flex flex-col gap-3.5">
          <Field label={t("webViews.show")}>
            <select
              className={select}
              value={search.blockiert ? "blockiert" : (search.status ?? "")}
              onChange={(event) => {
                const value = event.target.value;
                onChange(
                  value === "blockiert"
                    ? { blockiert: true, status: undefined }
                    : {
                        blockiert: undefined,
                        status: (value || undefined) as
                          | StatusFilter
                          | undefined,
                      },
                );
              }}
            >
              <option value="">{t("webViews.allOpen")}</option>
              <option value="blockiert">{t("webViews.blocked")}</option>
              {showStatus &&
                statusOptions.map((status) => (
                  <option key={status} value={status}>
                    {status === "alle"
                      ? t("webViews.includeDone")
                      : t(statusKey[status])}
                  </option>
                ))}
            </select>
          </Field>
          <Field label={t("webViews.createdBy")}>
            <select
              className={select}
              value={search.urheber ?? ""}
              onChange={(event) =>
                onChange({
                  urheber: (event.target.value || undefined) as
                    | Origin
                    | undefined,
                })
              }
            >
              <option value="">{t("webViews.anyone")}</option>
              {origins.map((origin) => (
                <option key={origin} value={origin}>
                  {t(originKey[origin])}
                </option>
              ))}
            </select>
          </Field>
          <Field label={t("webViews.assignee")}>
            <select
              className={select}
              value={search.wer ?? ""}
              onChange={(event) =>
                onChange({ wer: event.target.value || undefined })
              }
            >
              <option value="">{t("webViews.anyone")}</option>
              <option value={NOBODY}>{t("webViews.nobody")}</option>
              <optgroup label={t("labels.people")}>
                {actors.humans.map((actor) => (
                  <option key={actor.id} value={actor.handle}>
                    {actor.handle === me.handle
                      ? t("webViews.meSuffix", { name: actor.name })
                      : actor.name}
                  </option>
                ))}
              </optgroup>
              <optgroup label={t("labels.agents")}>
                {actors.agents.map((actor) => (
                  <option key={actor.id} value={actor.handle}>
                    {actor.handle}
                  </option>
                ))}
              </optgroup>
            </select>
          </Field>
          {showProject && (
            <Field label={t("labels.fieldProject")}>
              <select
                className={select}
                value={
                  search.projekt ??
                  (search.ebene ? `ebene:${search.ebene}` : "")
                }
                onChange={(event) => {
                  const value = event.target.value;
                  onChange(
                    value.startsWith("ebene:")
                      ? {
                          ebene: value.slice(6) as AlleSearch["ebene"],
                          projekt: undefined,
                        }
                      : { projekt: value || undefined, ebene: undefined },
                  );
                }}
              >
                <option value="">{t("webViews.anyone")}</option>
                {tiers.map((tier) => (
                  <optgroup key={tier} label={t(tierKey[tier])}>
                    <option value={`ebene:${tier}`}>
                      {t("webViews.allInTier", { tier: t(tierKey[tier]) })}
                    </option>
                    {projects.tree(tier).flatMap((project) => [
                      <option key={project.slug} value={project.slug}>
                        {project.name}
                      </option>,
                      ...project.children.map((child) => (
                        <option key={child.slug} value={child.slug}>
                          {project.name} › {child.name}
                        </option>
                      )),
                    ])}
                  </optgroup>
                ))}
              </select>
            </Field>
          )}
          <div className="grid grid-cols-2 gap-3">
            <Field label={t("labels.fieldWeight")}>
              <select
                className={select}
                value={search.gewicht ?? ""}
                onChange={(event) =>
                  onChange({
                    gewicht: (event.target.value || undefined) as
                      | Weight
                      | undefined,
                  })
                }
              >
                <option value="">{t("webViews.all")}</option>
                {(["big", "hard", "easy"] as Weight[]).map((weight) => (
                  <option key={weight} value={weight}>
                    {t(weightKey[weight])} · {t(weightFilterHintKey[weight])}
                  </option>
                ))}
              </select>
            </Field>
            <Field label={t("webViews.priority")}>
              <select
                className={select}
                value={search.prio ?? ""}
                onChange={(event) =>
                  onChange({
                    prio: (event.target.value || undefined) as
                      | Priority
                      | undefined,
                  })
                }
              >
                <option value="">{t("webViews.all")}</option>
                {(["high", "mid", "low"] as Priority[]).map((priority) => (
                  <option key={priority} value={priority}>
                    {t(priorityKey[priority])}
                  </option>
                ))}
              </select>
            </Field>
          </div>
          {tags.length > 0 && (
            <Field label={t("webViews.tag")}>
              <select
                className={select}
                value={search.tag ?? ""}
                onChange={(event) =>
                  onChange({ tag: event.target.value || undefined })
                }
              >
                <option value="">{t("webViews.all")}</option>
                {tags.map((tag) => (
                  <option key={tag} value={tag}>
                    #{tag}
                  </option>
                ))}
              </select>
            </Field>
          )}
          <button
            type="button"
            disabled={count === 0 && !search.wer && !search.ordnung}
            onClick={() => {
              reset();
              setOpen(false);
            }}
            className="press h-9 self-start rounded-full px-3 text-meta font-medium text-text-2 outline-none hover-fine:text-text focus-visible:outline-solid disabled:opacity-40 pointer-coarse:h-11"
          >
            {t("webViews.reset")}
          </button>
        </div>
      </Popover>
    </div>
  );
}
