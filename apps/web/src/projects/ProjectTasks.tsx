import {
  keepPreviousData,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useId, useRef, useState } from "react";
import { useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { opKey, opQuery } from "../lib/api";
import { playSound } from "../settings/sound";
import { useMe } from "../shell/data";
import { useShell } from "../shell/shell-state";
import { useTaskActions } from "../tasks/actions";
import { sideKey } from "../tasks/labels";
import type { Project, Side, TaskCard } from "../tasks/model";
import { TaskList, type TaskSection } from "../tasks/TaskList";
import { type BatchDrop, useDropByKey } from "../tasks/task-drag";
import { cx } from "../ui/cx";
import { IconPlus } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { useMediaQuery } from "../ui/media";
import { toast } from "../ui/Toast";
import { FilterBar } from "../views/FilterBar";
import { type AlleSearch, toTaskFilter } from "../views/filters";
import { useRememberedFilters } from "../views/remember";
import { useTaskSideDrag } from "./task-side-drag";

export const projectTasksQuery = (slug: string, filters: AlleSearch = {}) =>
  opQuery("task.list", {
    ...toTaskFilter(filters),
    project: slug,
    subprojects: true,
    limit: 500,
  });

type TaskGroup = { project: Project; tasks: TaskCard[] };

/** Own tasks first, then one section per sub-project. */
function sections(
  groups: TaskGroup[],
  keep: (task: TaskCard) => boolean = () => true,
): TaskSection[] {
  return groups.map(({ project, tasks }, index) => ({
    id: project.slug,
    label: index === 0 ? undefined : project.name,
    tasks: tasks.filter(keep),
  }));
}

function AddTask({ project, side }: { project: string; side: Side }) {
  const t = useT();
  const { openComposer } = useShell();
  return (
    <button
      type="button"
      onClick={() => openComposer({ project, side })}
      className="press group mt-1 flex h-11 w-full items-center gap-3 rounded-card px-0.5 text-meta font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:text-text focus-visible:outline-solid"
    >
      <span className="grid size-[22px] place-items-center rounded-full border border-dashed border-contrast/35">
        <IconPlus size={12} />
      </span>
      <span className="flex-1 text-left">
        {t("webLeftovers.taskFor", { side: t(sideKey[side]) })}
      </span>
      <Kbd
        shortcut="newTask"
        className="opacity-0 transition-opacity duration-150 group-hover:opacity-100"
      />
    </button>
  );
}

/**
 * The tasks of a project. Products get two columns, Sales | Produkt, with
 * the focus side emphasized; ← → moves the keyboard between them.
 */
export function ProjectTasks({
  project,
  subprojects,
}: {
  project: Project;
  subprojects: Project[];
}) {
  const me = useMe();
  const t = useT();
  const client = useQueryClient();
  const actions = useTaskActions();
  const pendingRef = useRef(false);
  const [pending, setPending] = useState(false);
  const [filters, setFilters] = useRememberedFilters(
    me.id,
    `projekt.${project.slug}`,
  );
  const filtered = Object.keys(filters).some((key) => key !== "ordnung");
  const { data, isPending, isPlaceholderData } = useQuery({
    ...projectTasksQuery(project.slug, filters),
    placeholderData: project.tier === "produkt" ? keepPreviousData : undefined,
  });
  const loading = isPending || isPlaceholderData;
  const moveSide = (task: TaskCard, side: Side, batch?: BatchDrop) => {
    if (pendingRef.current) return;
    pendingRef.current = true;
    setPending(true);
    const write = batch
      ? batch()
      : actions
          .run({
            task,
            name: "task.update",
            input: { id: task.num, side },
            undoLabel: t(
              side === "sales"
                ? "projectTaskSide.movedSales"
                : "projectTaskSide.movedProduct",
            ),
            inline: true,
          })
          .then(() => [task.num]);
    return write
      .then((changed) => {
        const queryKey = opKey("task.list");
        // Keep the committed side in cached rows if the refresh fails.
        client.setQueriesData<TaskCard[]>({ queryKey }, (rows) =>
          rows?.some((row) => changed.includes(row.num) && row.side !== side)
            ? rows.map((row) =>
                changed.includes(row.num) ? { ...row, side } : row,
              )
            : undefined,
        );
        return client
          .invalidateQueries({ queryKey }, { cancelRefetch: false })
          .then(() => changed);
      })
      .finally(() => {
        pendingRef.current = false;
        setPending(false);
      });
  };
  const groups = [project, ...subprojects].map((p) => ({
    project: p,
    tasks: data?.filter((task) => task.project === p.slug) ?? [],
  }));

  // Nothing to filter in an empty project; the bar stays while a filter is on.
  const bar =
    (data?.length ?? 0) > 0 || filtered ? (
      <div className="pb-3">
        <FilterBar
          search={filters}
          onChange={setFilters}
          showStatus
          showProject={false}
        />
      </div>
    ) : null;
  const none = t(
    filtered ? "webRoutes.allEmptyFiltered" : "webLeftovers.noOpenTasks",
  );

  if (project.tier !== "produkt")
    return isPending ? (
      <div className="min-h-48" />
    ) : (
      <>
        {bar}
        <TaskList sections={sections(groups)} hideProject empty={none} />
      </>
    );

  return (
    <>
      {loading ? <div className="min-h-48" /> : bar}
      {!isPending && (
        <div hidden={loading}>
          <ProductTaskSides
            key={project.slug}
            project={project}
            groups={groups}
            filters={filters}
            filtered={filtered}
            loading={loading}
            pending={pending}
            moveSide={moveSide}
          />
        </div>
      )}
    </>
  );
}

const sides: Side[] = ["sales", "produkt"];
const otherSide = (side: Side | null) =>
  side === "sales" ? "produkt" : "sales";

function ProductTaskSides({
  project,
  groups,
  filters,
  filtered,
  loading,
  pending,
  moveSide,
}: {
  project: Project;
  groups: TaskGroup[];
  filters: AlleSearch;
  filtered: boolean;
  loading: boolean;
  pending: boolean;
  moveSide: (
    task: TaskCard,
    side: Side,
    batch?: BatchDrop,
  ) => Promise<number[]> | undefined;
}) {
  const t = useT();
  const me = useMe();
  const [active, setActive] = useState<Side>(
    project.focus ??
      (groups.some((group) => group.tasks.some((task) => task.side === "sales"))
        ? "sales"
        : "produkt"),
  );
  const [selection, setSelection] = useState<{
    side: Side;
    num: number | null;
  }>();
  const label = {
    sales: t("projectTaskSide.sales"),
    produkt: t("projectTaskSide.product"),
  };
  const tabId = useId();
  const narrow = useMediaQuery("(width < 64rem)");
  const bySlug = new Map(groups.map((group) => [group.project.slug, group]));
  const tasks = groups.flatMap((group) => group.tasks);
  const newestFirst =
    filters.ordnung === "geaendert" ||
    (filters.status === "done" && filters.ordnung !== "faellig");
  const editable = (task: Pick<TaskCard, "status" | "project">) =>
    me.kind === "human" &&
    task.status !== "trash" &&
    task.project !== null &&
    bySlug.get(task.project)?.project.tier === "produkt";
  const move = (
    num: number,
    side: Side,
    focusRow = false,
    batch?: BatchDrop,
  ) => {
    const task = tasks.find((task) => task.num === num);
    if (!task || !editable(task) || (task.side ?? "produkt") === side) return;
    const saving = moveSide(task, side, batch);
    if (!saving) return;
    void saving
      .then(([first]) => {
        if (first === undefined) return;
        setActive(side);
        setSelection(focusRow ? { side, num: first } : undefined);
      })
      .catch(() => {
        const original = task.side ?? "produkt";
        setActive(original);
        setSelection(focusRow ? { side: original, num } : undefined);
        playSound("error");
        toast.error(t("projectTaskSide.moveFailed"));
      });
    return saving;
  };
  // Shift+←/→ and the row menu land like a drop: same lock, refusal and cue.
  const dropByKey = useDropByKey();
  const moveByKey = (
    task: TaskCard,
    side: Side,
    members?: TaskCard[],
    current?: (num: number) => TaskCard | undefined,
  ) =>
    dropByKey(
      task,
      { kind: "side", side, newestFirst },
      (held, op, write) =>
        op.op === "side" ? move(held.num, op.side, true, write) : undefined,
      members,
      current,
      editable,
    );
  const drag = useTaskSideDrag(
    (num, side, write) => move(num, side, false, write),
    (task) => editable(task) && !pending,
    newestFirst,
  );
  const moving = tasks.find((task) => task.num === drag.preview?.num);
  const placeholder =
    moving && (moving.side ?? "produkt") !== drag.preview?.target
      ? drag.preview
      : undefined;

  const activate = (side: Side, event: KeyboardEvent) => {
    setActive(side);
    if (
      event.target instanceof HTMLElement &&
      event.target.getAttribute("role") === "tab"
    ) {
      setSelection(undefined);
      (side === "sales" ? drag.salesTab : drag.productTab).current?.focus();
    } else if (side !== active) {
      setSelection({ side, num: null });
    }
  };
  useShortcut("list.left", (event) => activate("sales", event), {
    enabled: !loading,
  });
  useShortcut("list.right", (event) => activate("produkt", event), {
    enabled: !loading,
  });

  return (
    <div ref={drag.scope}>
      <div
        role="tablist"
        aria-label={t("projectTaskSide.sides")}
        className="mb-3 flex gap-2 lg:hidden"
      >
        {sides.map((side) => (
          <button
            key={side}
            ref={side === "sales" ? drag.bind.salesTab : drag.bind.productTab}
            id={`${tabId}-${side}`}
            type="button"
            role="tab"
            tabIndex={active === side ? 0 : -1}
            aria-selected={active === side}
            aria-controls={`${tabId}-panel-${side}`}
            className={cx(
              "press min-h-11 rounded-full px-4 text-meta font-medium",
              active === side ? "glass-lit text-text" : "text-text-2",
              drag.preview?.target === side &&
                "bg-strom/15 ring-1 ring-strom/60",
            )}
            onClick={() => setActive(side)}
          >
            {label[side]}
          </button>
        ))}
      </div>
      <div className="grid gap-x-8 gap-y-3 lg:grid-cols-2">
        {sides.map((side) => {
          const previewTask = placeholder?.target === side ? moving : undefined;
          const rows = sections(
            groups,
            (task) => (task.side ?? "produkt") === side,
          );
          for (const section of rows) {
            const all = bySlug.get(section.id)?.tasks ?? [];
            if (previewTask?.project === section.id) {
              const index = newestFirst
                ? 0
                : all
                    .slice(0, all.indexOf(previewTask))
                    .filter((task) => (task.side ?? "produkt") === side).length;
              section.tasks.splice(index, 0, previewTask);
            }
          }
          // With a filter on, the number is what is shown, not the project's.
          const count = filtered
            ? groups.reduce(
                (n, g) =>
                  n +
                  g.tasks.filter((task) => (task.side ?? "produkt") === side)
                    .length,
                0,
              )
            : groups.reduce((n, g) => n + g.project.open[side], 0);
          const emphasized = !project.focus || project.focus === side;
          return (
            <section
              key={side}
              id={`${tabId}-panel-${side}`}
              ref={side === "sales" ? drag.bind.sales : drag.bind.product}
              data-project-side={side}
              role={narrow ? "tabpanel" : undefined}
              aria-labelledby={narrow ? `${tabId}-${side}` : undefined}
              aria-label={narrow ? undefined : label[side]}
              tabIndex={-1}
              onPointerDown={(event) => {
                if (
                  (event.button === 1 ||
                    event.ctrlKey ||
                    event.metaKey ||
                    event.shiftKey) &&
                  (event.target as Element).closest("a[href]")
                ) {
                  if (event.button === 0) setActive(side);
                  event.preventDefault();
                  return;
                }
                setActive(side);
              }}
              onFocus={() => setActive(side)}
              className={cx(
                "min-w-0 rounded-card transition-[background-color,box-shadow] duration-150 motion-reduce:transition-none",
                active !== side && "hidden lg:block",
                placeholder?.target === side &&
                  "bg-strom/8 ring-1 ring-strom/45",
              )}
            >
              <h2 className="flex h-9 items-center gap-2.5 border-b border-line text-title font-semibold">
                <span className={emphasized ? "text-text" : "text-text-2"}>
                  {label[side]}
                </span>
                <span className="tabular text-text-3">{count}</span>
                {project.focus === side && (
                  <span className="ml-auto rounded-full bg-strom/18 px-2.5 py-0.5 text-[12px] font-semibold text-strom-ink shadow-[inset_0_0_0_1px_rgb(111_157_255/0.45)]">
                    {t("webLeftovers.focus")}
                  </span>
                )}
              </h2>
              <div
                className={cx(
                  "transition-opacity duration-150",
                  !emphasized &&
                    "opacity-[0.85] focus-within:opacity-100 hover-fine:opacity-100",
                )}
              >
                <TaskList
                  selectionKey={side}
                  sections={rows}
                  hideProject
                  keyboard={!loading && active === side}
                  selectNum={
                    selection?.side === side ? selection.num : undefined
                  }
                  onSelectionFocused={(num) => {
                    if (num === undefined)
                      (side === "sales"
                        ? drag.sales
                        : drag.product
                      ).current?.focus();
                    setSelection(undefined);
                  }}
                  onMoveSide={moveByKey}
                  drag={{ hideSource: true, phone: true }}
                  rowMenuItem={(task) => {
                    if (!editable(task)) return;
                    const destination = otherSide(task.side);
                    return {
                      label: t(
                        destination === "sales"
                          ? "projectTaskSide.moveSales"
                          : "projectTaskSide.moveProduct",
                      ),
                      shortcut:
                        destination === "sales"
                          ? "task.moveLeft"
                          : "task.moveRight",
                      disabled: Boolean(pending),
                      onSelect: () => moveByKey(task, destination),
                    };
                  }}
                  placeholder={previewTask ? placeholder : undefined}
                  empty={
                    <span className="text-text-3">
                      {t(
                        filtered
                          ? "webLeftovers.nothingMatches"
                          : "webTasks.nothingOpen",
                      )}
                    </span>
                  }
                  footer={<AddTask project={project.slug} side={side} />}
                />
              </div>
            </section>
          );
        })}
      </div>
    </div>
  );
}
