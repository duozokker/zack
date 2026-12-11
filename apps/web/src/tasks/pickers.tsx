import { useQuery } from "@tanstack/react-query";
import { Command } from "cmdk";
import { type ReactNode, useDeferredValue, useMemo, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useActors, useMe, useProjects } from "../shell/data";
import { useShell } from "../shell/shell-state";
import { Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import {
  IconCalendar,
  IconCheck,
  IconClose,
  IconFlag,
  WeightGlyph,
} from "../ui/icons";
import { listHeading, listItem } from "../ui/Menu";
import { useTaskActions } from "./actions";
import {
  priorityKey,
  sideKey,
  tierKey,
  weightHintKey,
  weightKey,
} from "./labels";
import {
  addDays,
  agentRefusal,
  dueLabel,
  isoDate,
  type Priority,
  type Side,
  type TaskCard,
  tiers,
  type Weight,
} from "./model";

export type FieldKind =
  | "assignee"
  | "project"
  | "side"
  | "weight"
  | "priority"
  | "plan"
  | "due";

const pickerTitle: Record<FieldKind, PlainKey> = {
  assignee: "capture.assignTo",
  project: "capture.chooseProject",
  side: "capture.chooseSide",
  weight: "capture.chooseWeight",
  priority: "capture.choosePriority",
  plan: "capture.planFor",
  due: "capture.dueOn",
};

/** Sentinel for "no value"; cmdk needs string values. */
export const NONE = "__none";

export type PickerOption = {
  value: string;
  label: string;
  group?: string;
  icon?: ReactNode;
  hint?: string;
  keywords?: string[];
  disabled?: boolean;
  indent?: boolean;
};

/** The values a picker edits; a task or the composer's draft. */
export type PickerValues = {
  assignee?: string | null;
  project?: string | null;
  side?: Side | null;
  weight?: Weight;
  status?: TaskCard["status"];
  agentRefusal?: ReturnType<typeof agentRefusal>;
  priority?: Priority;
  plannedOn?: string | null;
  dueOn?: string | null;
};

const priorityIcon: Record<Priority, ReactNode> = {
  high: <IconFlag size={15} className="text-glut" />,
  mid: <IconFlag size={15} className="text-text-2" />,
  low: <IconFlag size={15} className="text-text-3 opacity-60" />,
};

/** Options for one field, built from cached actors and projects. */
export function usePickerOptions(
  kind: FieldKind,
  values: PickerValues,
): PickerOption[] {
  const t = useT();
  const language = useLanguage();
  const actors = useActors();
  const { tree, bySlug, hue } = useProjects();
  const me = useMe();
  return useMemo(() => {
    switch (kind) {
      case "assignee": {
        const refusal = values.agentRefusal ?? agentRefusal(values);
        return [
          {
            value: NONE,
            label: t("capture.nobody"),
            keywords: ["niemand", "keiner", "nobody", "none"],
          },
          ...actors.humans.map((a) => ({
            value: a.handle,
            label:
              a.handle === me.handle
                ? `${a.name} (${t("capture.meShort")})`
                : a.name,
            group: t("labels.people"),
            keywords: [a.handle, a.name],
            icon: <Avatar actor={a} size="xs" />,
          })),
          ...actors.agents.map((a) => ({
            value: a.handle,
            label: a.handle,
            group: t("labels.agents"),
            keywords: [a.handle, a.name],
            icon: <Avatar actor={a} size="xs" />,
            disabled: !!refusal,
            hint: refusal ? t(refusal) : undefined,
          })),
        ];
      }
      case "project":
        return [
          { value: NONE, label: t("capture.noProject") },
          ...tiers.flatMap((tier) =>
            tree(tier).flatMap((project) => [
              {
                value: project.slug,
                label: project.name,
                group: t(tierKey[tier]),
                keywords: [project.slug],
                icon: <Bead hue={hue(project.slug)} size={9} />,
              },
              ...project.children.map((child) => ({
                value: child.slug,
                label: child.name,
                group: t(tierKey[tier]),
                keywords: [child.slug, project.name],
                indent: true,
              })),
            ]),
          ),
        ];
      case "side": {
        const product = values.project
          ? bySlug.get(values.project)?.tier === "produkt"
          : false;
        return (["sales", "produkt"] as const).map((side) => ({
          value: side,
          label: t(sideKey[side]),
          icon: (
            <Bead
              hue={
                side === "sales" ? "var(--color-rose)" : "var(--color-gunmetal)"
              }
              size={9}
            />
          ),
          disabled: !product,
          hint: product ? undefined : t("capture.productsOnly"),
        }));
      }
      case "weight":
        return (["big", "hard", "easy"] as const).map((weight) => ({
          value: weight,
          label: t(weightKey[weight]),
          hint: t(weightHintKey[weight]),
          icon: <WeightGlyph weight={weight} className="text-text-2" />,
        }));
      case "priority":
        return (["high", "mid", "low"] as const).map((priority) => ({
          value: priority,
          label: t(priorityKey[priority]),
          icon: priorityIcon[priority],
        }));
      case "plan":
      case "due": {
        const now = new Date();
        const monday = addDays(now, (8 - now.getDay()) % 7 || 7);
        const friday = addDays(now, (5 - now.getDay() + 7) % 7 || 7);
        const rawDates: [string, Date][] = [
          [t("dates.today"), now],
          [t("dates.tomorrow"), addDays(now, 1)],
          [t("desktopCapture.friday"), friday],
          [t("capture.nextMonday"), monday],
        ];
        if (kind === "due")
          rawDates.push([t("capture.inTwoWeeks"), addDays(now, 14)]);
        const seen = new Set<string>();
        const options = rawDates.flatMap(([label, date]) => {
          const value = isoDate(date);
          if (seen.has(value)) return [];
          seen.add(value);
          const hint = dueLabel(value, now, language);
          return [
            {
              value,
              label,
              hint: hint === label ? undefined : hint,
            },
          ];
        });
        return [
          ...options,
          {
            value: NONE,
            label:
              kind === "plan" ? t("capture.unscheduled") : t("capture.noDate"),
          },
        ];
      }
    }
  }, [kind, values, actors, tree, bySlug, hue, me.handle, t, language]);
}

export function currentValue(kind: FieldKind, values: PickerValues): string {
  const value =
    kind === "due"
      ? values.dueOn
      : kind === "plan"
        ? values.plannedOn
        : kind === "assignee"
          ? values.assignee
          : values[kind];
  return value ?? NONE;
}

/**
 * A filterable, keyboard-driven option list (cmdk). Type to filter, arrows
 * to move, Enter to choose. The due picker also accepts a typed date.
 */
export function PickerCommand({
  kind,
  values,
  onSelect,
  forward = false,
  className,
}: {
  kind: FieldKind;
  values: PickerValues;
  onSelect: (value: string | null) => void;
  /** Passing a task on: nobody is no option, and it starts on someone else. */
  forward?: boolean;
  className?: string;
}) {
  const t = useT();
  const me = useMe();
  const [search, setSearch] = useState("");
  const language = useLanguage();
  const deferredSearch = useDeferredValue(search.trim());
  const datePicker = kind === "due" || kind === "plan";
  const parsedDue = useQuery({
    ...opQuery("time.parse", { text: deferredSearch, locale: language }),
    enabled: datePicker && deferredSearch.length > 0,
    staleTime: 60_000,
  }).data?.match;
  const all = usePickerOptions(kind, values);
  const options = forward ? all.filter((o) => o.value !== NONE) : all;
  const parsedOption =
    datePicker && parsedDue?.date
      ? {
          value: parsedDue.date,
          label: parsedDue.label,
          hint: parsedDue.date,
          icon: <IconCalendar size={14} className="text-strom" />,
          keywords: [deferredSearch, parsedDue.raw],
        }
      : null;
  const current = currentValue(kind, values);
  const groups = parsedOption ? [] : [...new Set(options.map((o) => o.group))];
  // Assigning starts on the current assignee (or me), forwarding on the
  // first other human; "Niemand" is never where Enter lands by itself.
  const start =
    kind !== "assignee"
      ? undefined
      : forward
        ? options.find(
            (o) =>
              o.group === t("labels.people") &&
              o.value !== current &&
              o.value !== me.handle,
          )
        : (options.find((o) => o.value === current && o.value !== NONE) ??
          options.find((o) => o.value === me.handle));
  return (
    <Command
      label={t(pickerTitle[kind])}
      loop
      value={parsedOption?.value}
      defaultValue={start ? `${start.value} ${start.label}` : undefined}
      className={cx("flex flex-col", className)}
    >
      <Command.Input
        autoFocus
        value={search}
        onValueChange={setSearch}
        placeholder={
          kind === "due"
            ? t("capture.dueExample")
            : t("capture.pickerSearch", { title: t(pickerTitle[kind]) })
        }
        data-own-size=""
        className="h-[52px] w-full border-b border-line bg-transparent px-[18px] text-[17px] font-medium text-text outline-none placeholder:font-normal placeholder:text-text-3"
      />
      <Command.List className="max-h-[min(360px,50vh)] scroll-py-1.5 overflow-y-auto overscroll-contain p-1.5">
        <Command.Empty className="px-3 py-6 text-center text-meta text-text-2">
          {t("capture.nothingFound")}
        </Command.Empty>
        {parsedOption && (
          <Command.Group
            heading={t("capture.parsedDate")}
            className={listHeading}
          >
            <Command.Item
              key={`parsed-${parsedOption.value}`}
              value={parsedOption.value}
              keywords={parsedOption.keywords}
              onSelect={() => onSelect(parsedOption.value)}
              className={listItem}
            >
              <span className="flex w-5 shrink-0 items-center justify-center">
                {parsedOption.icon}
              </span>
              <span className="flex-1 truncate">{parsedOption.label}</span>
              <span className="shrink-0 font-mono text-[12px] text-text-2">
                {parsedOption.hint}
              </span>
            </Command.Item>
          </Command.Group>
        )}
        {groups.map((group) => (
          <Command.Group
            key={group ?? "none"}
            heading={group}
            className={listHeading}
          >
            {options
              .filter((o) => o.group === group)
              .map((option) => (
                <Command.Item
                  key={option.value}
                  value={`${option.value} ${option.label}`}
                  keywords={option.keywords}
                  disabled={option.disabled}
                  onSelect={() =>
                    onSelect(option.value === NONE ? null : option.value)
                  }
                  className={cx(listItem, option.indent && "pl-7")}
                >
                  {option.icon && (
                    <span className="flex w-5 shrink-0 items-center justify-center">
                      {option.icon}
                    </span>
                  )}
                  <span className="flex-1 truncate">{option.label}</span>
                  {option.hint && (
                    <span className="shrink-0 text-[12px] text-text-2">
                      {option.hint}
                    </span>
                  )}
                  {option.value === current && (
                    <IconCheck size={15} className="shrink-0 text-strom" />
                  )}
                </Command.Item>
              ))}
          </Command.Group>
        ))}
      </Command.List>
      {datePicker && (
        <label className="flex items-center gap-2 border-t border-line px-4 py-2.5 text-meta text-text-2">
          {t("capture.date")}
          <input
            type="date"
            defaultValue={
              (kind === "plan" ? values.plannedOn : values.dueOn) ?? ""
            }
            onChange={(event) =>
              event.target.value && onSelect(event.target.value)
            }
            className="well ml-auto h-9 rounded-[10px] px-2.5 text-meta text-text outline-none [color-scheme:dark] focus-visible:outline-solid"
          />
        </label>
      )}
    </Command>
  );
}

/** Applies a picked value to a task through the matching op. */
export function useApplyField() {
  const t = useT();
  const actions = useTaskActions();
  return (
    kind: FieldKind,
    task: Pick<TaskCard, "num" | "title">,
    value: string | null,
  ) => {
    const quiet = (promise: Promise<unknown>) =>
      void promise.catch(() => undefined);
    switch (kind) {
      case "assignee":
        return void actions.assign(task, value);
      case "project":
        return quiet(
          actions.update(
            task,
            { project: value },
            { undoLabel: t("capture.projectChanged") },
          ),
        );
      case "side":
        return quiet(
          actions.update(
            task,
            { side: value as Side | null },
            { undoLabel: t("capture.sideChanged") },
          ),
        );
      case "weight":
        return quiet(
          actions.update(
            task,
            { weight: value as Weight },
            { undoLabel: t("capture.weightChanged") },
          ),
        );
      case "priority":
        return quiet(
          actions.update(
            task,
            { priority: value as Priority },
            { undoLabel: t("capture.priorityChanged") },
          ),
        );
      case "plan":
        return void actions.plan(task, value);
      case "due":
        return quiet(
          actions.update(
            task,
            { dueOn: value },
            { undoLabel: t("capture.dueChanged") },
          ),
        );
    }
  };
}

/**
 * The picker that list shortcuts (A, P, #) open: a small command bar for the
 * selected task. Not animated, because it is opened by keyboard.
 */
export function QuickPicker() {
  const t = useT();
  const { picker, closePicker } = useShell();
  const apply = useApplyField();
  const task = picker?.task;
  return (
    <Dialog
      open={!!picker}
      onOpenChange={(open) => !open && closePicker()}
      title={picker ? t(pickerTitle[picker.kind]) : t("capture.choose")}
      hideTitle
      animated={false}
      placement="top"
      className="w-[min(480px,calc(100vw-32px))] overflow-hidden rounded-[24px]"
    >
      {picker && task && (
        <>
          <div className="flex items-center gap-2 pt-3.5 pr-3 pl-[18px] text-meta text-text-2">
            <span className="shrink-0 font-mono whitespace-nowrap text-text-3">
              Z-{task.num}
            </span>
            <span className="truncate">{task.title}</span>
            <button
              type="button"
              aria-label={t("common.close")}
              onClick={closePicker}
              className="ml-auto flex size-7 items-center justify-center rounded-full text-text-3 outline-none hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid"
            >
              <IconClose size={14} />
            </button>
          </div>
          <PickerCommand
            kind={picker.kind}
            values={{
              ...task,
              dueOn: task.dueOn,
              plannedOn: task.plannedOn,
            }}
            onSelect={(value) => {
              apply(picker.kind, task, value);
              closePicker();
            }}
          />
        </>
      )}
    </Dialog>
  );
}
