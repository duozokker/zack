import { useQuery } from "@tanstack/react-query";
import { useLocation, useNavigate, useSearch } from "@tanstack/react-router";
import { formatDayMonth, type Language } from "@zack/i18n";
import { Command } from "cmdk";
import {
  type ReactNode,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { type PlainKey, type Translate, useLanguage, useT } from "../i18n";
import { type IdeaStage, ideaId } from "../ideas/model";
import { openQuickIdea } from "../ideas/QuickIdeaDialog";
import { opQuery } from "../lib/api";
import { useSignOut } from "../lib/auth-client";
import { openSettings } from "../settings/Settings";
import { useAreaOn, usePlaceVisible } from "../shell/areas";
import { useActors, useMe, useProjects } from "../shell/data";
import { allNav } from "../shell/nav";
import { toggleRail } from "../shell/Rail";
import { useOpenTask, useShell } from "../shell/shell-state";
import { openTranscript } from "../sources/TranscriptDrop";
import { useTaskActions } from "../tasks/actions";
import { statusKey, tierKey } from "../tasks/labels";
import { addDays, isoDate, type TaskCard, taskId } from "../tasks/model";
import { useTask } from "../tasks/queries";
import { requestBlocker } from "../tasks/TaskPanel";
import { useTimer } from "../time/Timer";
import { Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import {
  IconAll,
  IconAsse,
  IconBacklog,
  IconBlock,
  IconBulb,
  IconCalendar,
  IconCheck,
  IconClock,
  IconFlag,
  IconFolder,
  IconHistory,
  IconKeyboard,
  IconLogout,
  IconPause,
  IconPin,
  IconPlay,
  IconPlus,
  IconSearch,
  IconSettings,
  IconSidebar,
  IconToday,
  IconTranscript,
  IconTrash,
  IconUser,
  IconWiki,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { ringState, StateRing } from "../ui/StateRing";
import {
  chooseSelectedId,
  type PaletteCategory,
  quickAssignQuery,
  scorePaletteItem,
} from "./palette-rank";
import { type RecentPlace, useRecents, useTrackRecents } from "./recents";
import type { ShortcutId } from "./shortcuts";

const groupClass =
  "[&_[cmdk-group-heading]]:px-3.5 [&_[cmdk-group-heading]]:pt-3 [&_[cmdk-group-heading]]:pb-1.5 [&_[cmdk-group-heading]]:text-eyebrow [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:text-text-3";

const ideaStageKey: Record<IdeaStage, PlainKey> = {
  funke: "webKeyboard.ideaStageSpark",
  auswahl: "webKeyboard.ideaStageShortlist",
  validierung: "webKeyboard.ideaStageValidation",
  bauen: "webKeyboard.ideaStageBuild",
  geparkt: "webKeyboard.ideaStageParked",
  verworfen: "webKeyboard.ideaStageDropped",
};

function formatRangeSpan(from: string, to: string, language: Language) {
  const start = formatDayMonth(language, new Date(`${from}T12:00:00`));
  if (from === to) return start;
  const end = formatDayMonth(language, new Date(`${to}T12:00:00`));
  return `${start} – ${end}`;
}

type PaletteEntry = {
  id: string;
  groupId: string;
  groupLabel: string;
  groupTruncate?: boolean;
  label: string;
  keywords?: string[];
  category: PaletteCategory;
  serverMatched?: boolean;
  icon?: ReactNode;
  shortcut?: ShortcutId;
  hint?: ReactNode;
  indent?: boolean;
  render?: ReactNode;
  onSelect: () => void;
};

function ItemRow({
  entry,
  value,
}: {
  entry: PaletteEntry;
  value: PaletteEntry["id"];
}) {
  return (
    <Command.Item
      value={value}
      onSelect={entry.onSelect}
      className={cx(
        "group/item flex h-[42px] items-center gap-3 rounded-[12px] px-3.5 text-[14.5px] font-medium text-text outline-none select-none data-[selected=true]:bg-[linear-gradient(180deg,rgb(140_175_255/0.24),rgb(111_157_255/0.12))] data-[selected=true]:shadow-[inset_0_0_0_1px_rgb(150_185_255/0.34),inset_0_1px_0_rgb(255_255_255/0.2)] pointer-coarse:h-12",
        entry.indent && "pl-9 text-[13.5px] font-normal text-text-2",
      )}
    >
      <span className="flex w-[18px] shrink-0 justify-center text-text-2 group-data-[selected=true]/item:text-text">
        {entry.icon}
      </span>
      <span className="flex min-w-0 flex-1 items-baseline truncate">
        {entry.render ?? entry.label}
      </span>
      {entry.hint && (
        <span className="shrink-0 text-[12.5px] font-normal text-text-2">
          {entry.hint}
        </span>
      )}
      {entry.shortcut && <Kbd shortcut={entry.shortcut} />}
    </Command.Item>
  );
}

/**
 * ⌘K: go anywhere, act on the focused/open task, find people, tasks, projects,
 * trash, history ranges and wiki pages. Opens without animation (used 100+/day).
 */
export function CommandPalette() {
  useTrackRecents();
  const t = useT();
  const { paletteOpen, setPaletteOpen } = useShell();
  return (
    <Dialog
      open={paletteOpen}
      onOpenChange={setPaletteOpen}
      title={t("webKeyboard.commandsAndSearch")}
      hideTitle
      animated={false}
      placement="top"
      className="overflow-hidden sm:w-[min(660px,calc(100vw-32px))] sm:rounded-[26px]"
    >
      {paletteOpen && <Palette close={() => setPaletteOpen(false)} />}
    </Dialog>
  );
}

function Palette({ close }: { close: () => void }) {
  const t = useT();
  const language = useLanguage();
  const shell = useShell();
  const me = useMe();
  const actors = useActors();
  const timer = useTimer();
  const visible = usePlaceVisible();
  const ideas = useAreaOn("ideas");
  const asse = useAreaOn("asse");
  const wiki = useAreaOn("wiki");
  const projects = useProjects();
  const navigate = useNavigate();
  const pathname = useLocation({ select: (location) => location.pathname });
  const signOut = useSignOut();
  const openTask = useOpenTask();
  const actions = useTaskActions();
  const { t: panelNum } = useSearch({ strict: false });
  const panelTask = useTask(panelNum).data;
  const recents = useRecents(me.handle);

  const [query, setQuery] = useState("");
  const [includeArchived, setIncludeArchived] = useState(false);
  const trimmed = query.trim();
  const deferred = useDeferredValue(trimmed);

  const searchQuery = useQuery({
    ...opQuery("search", {
      query: deferred,
      limit: 6,
      ...(includeArchived ? { includeArchived: true } : {}),
    }),
    enabled: deferred.length > 0,
    placeholderData: (previous) => previous,
  });
  const results =
    deferred.length > 0 && searchQuery.data ? searchQuery.data : undefined;

  const dateQuery = useQuery({
    ...opQuery("time.parse", { text: deferred, locale: language }),
    enabled: deferred.length >= 2,
    staleTime: 60_000,
    retry: false,
  });
  // Only a parse of what is in the field right now: a deferred "Freitag" must
  // not act while the field already says "Montag".
  const parsedDate =
    deferred === trimmed && deferred.length >= 2 && dateQuery.data
      ? dateQuery.data
      : undefined;

  const currentProjectSlug = pathname.match(/^\/projekte\/([^/]+)$/)?.[1];
  const currentProject = currentProjectSlug
    ? projects.bySlug.get(decodeURIComponent(currentProjectSlug))
    : undefined;

  const task:
    | (Pick<TaskCard, "num" | "title" | "status" | "weight"> &
        Partial<TaskCard>)
    | null = panelTask ?? shell.selected;

  const card =
    shell.selected && task && shell.selected.num === task.num
      ? shell.selected
      : (panelTask ?? null);

  const tomorrowIso = isoDate(addDays(new Date(), 1));
  const listRef = useRef<HTMLDivElement>(null);

  // Build sections cleanly for both empty (contextual) and searching states.
  const groups = useMemo(() => {
    const run = (action: () => void) => () => {
      close();
      action();
    };
    const entries: PaletteEntry[] = [];

    // 1. Pinned current project (only in empty default view)
    if (!trimmed && currentProject) {
      const groupId = "pinned-project";
      const groupLabel = t("webKeyboard.pinnedProject", {
        name: currentProject.name,
      });
      entries.push(
        {
          id: `pin:new:${currentProject.slug}`,
          groupId,
          groupLabel,
          label: t("webKeyboard.newTaskInProject", {
            name: currentProject.name,
          }),
          category: "action",
          icon: <Bead hue={projects.hue(currentProject.slug)} size={9} />,
          shortcut: "newTask",
          onSelect: run(() =>
            shell.openComposer({
              project: currentProject.slug,
              side: currentProject.focus,
              instant: true,
            }),
          ),
        },
        {
          id: `pin:timeline:${currentProject.slug}`,
          groupId,
          groupLabel,
          label: t("webKeyboard.projectTimeline", {
            name: currentProject.name,
          }),
          category: "destination",
          icon: <IconPin size={14} />,
          onSelect: run(
            () =>
              void navigate({
                to: "/projekte/$slug",
                params: { slug: currentProject.slug },
                search: { tab: "timeline" },
              }),
          ),
        },
        {
          id: `pin:tasks:${currentProject.slug}`,
          groupId,
          groupLabel,
          label: t("webKeyboard.projectAllTasks", {
            name: currentProject.name,
          }),
          category: "destination",
          icon: <IconAll size={14} />,
          onSelect: run(
            () =>
              void navigate({
                to: "/alle",
                search: { projekt: currentProject.slug },
              }),
          ),
        },
      );
    }

    // 2. Contextual verbs for the focused or open task
    if (task) {
      const groupId = "task-context";
      const groupLabel = `${taskId(task.num)} · ${task.title}`;
      const pushVerb = (
        item: Omit<
          PaletteEntry,
          "groupId" | "groupLabel" | "groupTruncate" | "category"
        >,
      ) =>
        entries.push({
          ...item,
          groupId,
          groupLabel,
          groupTruncate: true,
          category: "task-verb",
        });

      if (task.status === "draft") {
        pushVerb({
          id: "verb:approve",
          label: t("webKeyboard.approveDraft"),
          keywords: ["freigeben", "annehmen", "approve", "draft"],
          icon: <IconCheck size={14} />,
          shortcut: "task.assign",
          onSelect: run(() => actions.approve(task)),
        });
        pushVerb({
          id: "verb:reject",
          label: t("webKeyboard.rejectDraft"),
          keywords: ["verwerfen", "ablehnen", "reject", "discard", "draft"],
          icon: <IconTrash size={14} />,
          shortcut: "task.done",
          onSelect: run(() => actions.reject(task)),
        });
      } else {
        pushVerb({
          id: "verb:start",
          label:
            task.status === "doing" ? t("webTasks.pause") : t("webTasks.start"),
          keywords:
            task.status === "doing"
              ? ["pause", "stoppen", "anhalten", "stop"]
              : ["start", "beginnen", "arbeiten", "work"],
          icon:
            task.status === "doing" ? (
              <IconPause size={14} />
            ) : (
              <IconPlay size={14} />
            ),
          shortcut: "task.start",
          onSelect: run(() => actions.toggleStart(task)),
        });
        pushVerb({
          id: "verb:done",
          label: t("webTasks.markDone"),
          keywords: ["erledigt", "fertig", "abschließen", "done", "complete"],
          icon: <IconCheck size={14} />,
          shortcut: "task.done",
          onSelect: run(() => actions.complete(task)),
        });
        pushVerb({
          id: "verb:tomorrow",
          label: t("webKeyboard.setTomorrow"),
          keywords: ["morgen", "tomorrow", "verschieben", "snooze", "termin"],
          icon: <IconCalendar size={14} />,
          onSelect: run(() => {
            void actions
              .update(
                task,
                { dueOn: tomorrowIso },
                { undoLabel: t("webKeyboard.setTomorrowDone") },
              )
              .catch(() => undefined);
          }),
        });
        if (card) {
          pushVerb({
            id: "verb:due",
            label: t("webKeyboard.setDueEllipsis"),
            keywords: ["fällig", "datum", "termin", "frist", "due", "date"],
            icon: <IconCalendar size={14} />,
            onSelect: run(() => shell.openPicker("due", card)),
          });
          if (!["draft", "done", "trash"].includes(card.status))
            pushVerb({
              id: "verb:plan",
              label: t("webTasks.scheduleForDay"),
              keywords: [
                "planen",
                "einplanen",
                "tag",
                "morgen",
                "freitag",
                "schedule",
                "day",
              ],
              icon: <IconToday size={14} />,
              shortcut: "task.plan",
              onSelect: run(() => shell.openPicker("plan", card)),
            });
          pushVerb({
            id: "verb:assign",
            label: t("webTasks.assignEllipsis"),
            keywords: [
              "zuweisen",
              "person",
              "delegieren",
              "assign",
              "wer",
              "who",
            ],
            icon: <IconUser size={14} />,
            shortcut: "task.assign",
            onSelect: run(() => shell.openPicker("assignee", card)),
          });
          if (card.blocker) {
            pushVerb({
              id: "verb:unblock",
              label: t("webTasks.removeBlocker"),
              keywords: ["entblocken", "unblock", "weiter", "clear", "blocker"],
              icon: <IconBlock size={14} />,
              onSelect: run(() => actions.unblock(card)),
            });
          } else {
            pushVerb({
              id: "verb:block",
              label: t("webTasks.setBlockerEllipsis"),
              keywords: ["blocker", "blockiert", "wartet", "block", "blocked"],
              icon: <IconBlock size={14} />,
              onSelect: run(() => {
                openTask(card.num);
                requestBlocker(card.num);
              }),
            });
          }
        }
        pushVerb({
          id: "verb:backlog",
          label: t("webTasks.toBacklog"),
          keywords: ["backlog", "später", "parken", "later"],
          icon: <IconBacklog size={14} />,
          shortcut: "task.backlog",
          onSelect: run(() => actions.toBacklog(task)),
        });
        if (card) {
          pushVerb({
            id: "verb:project",
            label: t("webKeyboard.moveToProject"),
            keywords: ["projekt", "verschieben", "project", "move"],
            icon: <IconFolder size={14} />,
            shortcut: "task.project",
            onSelect: run(() => shell.openPicker("project", card)),
          });
          pushVerb({
            id: "verb:priority",
            label: t("webKeyboard.changePriority"),
            keywords: [
              "prio",
              "priorität",
              "dringend",
              "hoch",
              "priority",
              "urgent",
            ],
            icon: <IconFlag size={14} />,
            shortcut: "task.priority",
            onSelect: run(() => shell.openPicker("priority", card)),
          });
        }
      }

      // Dynamic quick-schedule verb when typing a future date with a focused task
      if (
        trimmed &&
        parsedDate?.match?.date &&
        parsedDate.match.date >= parsedDate.today &&
        parsedDate.match.date !== tomorrowIso
      ) {
        const dueDate = parsedDate.match.date;
        const dueLabelText = parsedDate.match.label;
        pushVerb({
          id: `verb:due-parsed:${dueDate}`,
          label: t("webKeyboard.setDueParsed", { date: dueLabelText }),
          keywords: [trimmed, parsedDate.match.raw],
          serverMatched: true,
          icon: <IconCalendar size={14} className="text-strom" />,
          hint: dueDate,
          onSelect: run(() => {
            void actions
              .update(
                task,
                { dueOn: dueDate },
                {
                  undoLabel: t("webKeyboard.dueParsedUndo", {
                    date: dueLabelText,
                  }),
                },
              )
              .catch(() => undefined);
          }),
        });
      }

      // Dynamic quick-assign when typing a person name (or "an <name>" / "to <name>") with a focused task
      if (trimmed && card && task.status !== "draft") {
        const cleanPersonQuery = quickAssignQuery(trimmed);
        if (cleanPersonQuery.length >= 2) {
          const matchedPeople = actors.list.filter(
            (a) =>
              !(card.weight === "hard" && a.kind === "agent") &&
              (a.handle.toLowerCase().startsWith(cleanPersonQuery) ||
                a.name.toLowerCase().includes(cleanPersonQuery)),
          );
          for (const person of matchedPeople.slice(0, 2)) {
            pushVerb({
              id: `verb:assign-to:${person.handle}`,
              label: t("webKeyboard.assignToPerson", {
                name: person.kind === "agent" ? person.handle : person.name,
              }),
              keywords: [
                trimmed,
                person.handle,
                person.name,
                `an ${person.handle}`,
                `an ${person.name}`,
                `to ${person.handle}`,
                `to ${person.name}`,
              ],
              icon: <Avatar actor={person} size="xs" />,
              hint: `@${person.handle}`,
              onSelect: run(() => actions.assign(card, person.handle)),
            });
          }
        }
      }

      if (panelNum !== task.num) {
        pushVerb({
          id: "verb:open",
          label: t("webKeyboard.openDetails"),
          keywords: ["öffnen", "details", "ansehen", "open", "view"],
          icon: <IconSearch size={14} />,
          shortcut: "list.open",
          onSelect: run(() => openTask(task.num)),
        });
      }
      pushVerb({
        id: "verb:trash",
        label: t("webTasks.toTrash"),
        keywords: ["löschen", "weg", "entfernen", "trash", "delete"],
        icon: <IconTrash size={14} />,
        onSelect: run(() => actions.toTrash(task)),
      });
    }

    // 3. Recent places (empty query); without any, "Gehe zu" already lists every page
    if (!trimmed) {
      const visibleRecents = recents
        .filter((item) => {
          if (item.kind === "page" && item.to === pathname) return false;
          if (item.kind === "project" && item.slug === currentProject?.slug)
            return false;
          if (item.kind === "task" && item.num === panelNum) return false;
          // A switched-off area takes its places out of the palette.
          if (item.kind === "page") return visible(item.to);
          if (item.kind === "doc") return wiki;
          if (item.kind === "idea") return ideas;
          return true;
        })
        .slice(0, 5);

      for (const recent of visibleRecents) {
        const entry = recentToEntry(
          recent,
          t,
          projects,
          navigate,
          openTask,
          run,
        );
        if (entry) entries.push(entry);
      }
    }

    // 4. Time range in History (when query parses to a past/current range or date)
    if (
      trimmed &&
      parsedDate?.match?.range &&
      parsedDate.match.range.from <= parsedDate.today
    ) {
      const { from, to } = parsedDate.match.range;
      const rangeLabel = parsedDate.match.label;
      entries.push({
        id: `history:${from}:${to}`,
        groupId: "history",
        groupLabel: t("nav.history"),
        label: t("webKeyboard.historyRange", { range: rangeLabel }),
        keywords: [
          trimmed,
          parsedDate.match.raw,
          "verlauf",
          "historie",
          "zeitraum",
          "history",
          "range",
        ],
        category: "history-range",
        icon: <IconHistory size={14} className="text-strom" />,
        hint: formatRangeSpan(from, to, language),
        onSelect: run(
          () =>
            void navigate({
              to: "/verlauf",
              search: { ab: from, bis: to, zeit: rangeLabel },
            }),
        ),
      });
    }

    // 5. People search (sync from cached actors + enriched with server openTasks)
    const shownPersonTaskNums = new Set<number>();
    if (trimmed) {
      const serverActors = new Map(
        (results?.actors ?? []).map((a) => [a.handle, a]),
      );
      const cleanQ = trimmed.replace(/^@/, "").toLowerCase();
      const matchedActors = actors.list.filter(
        (actor) =>
          actor.handle.toLowerCase().includes(cleanQ) ||
          actor.name.toLowerCase().includes(cleanQ) ||
          serverActors.has(actor.handle),
      );
      for (const actor of matchedActors.slice(0, 4)) {
        const enriched = serverActors.get(actor.handle);
        const count = enriched?.openCount;
        const displayName = actor.kind === "agent" ? actor.handle : actor.name;
        entries.push({
          id: `person:${actor.handle}`,
          groupId: "people",
          groupLabel: t("webKeyboard.peopleGroup"),
          label: displayName,
          keywords: [actor.handle, `@${actor.handle}`, actor.name, "team"],
          category: "person",
          icon: <Avatar actor={actor} size="xs" me={actor.id === me.id} />,
          hint:
            count !== undefined
              ? t("webKeyboard.openTaskCount", { count })
              : t("webKeyboard.openTasksHint"),
          render: (
            <>
              <span className="truncate">{displayName}</span>
              {actor.kind !== "agent" && (
                <span className="ml-2 shrink-0 font-mono text-[12px] font-normal text-text-3">
                  @{actor.handle}
                </span>
              )}
            </>
          ),
          onSelect: run(
            () =>
              void navigate({
                to: "/alle",
                search: { wer: actor.handle },
              }),
          ),
        });
        for (const openTaskItem of (enriched?.openTasks ?? []).slice(0, 3)) {
          shownPersonTaskNums.add(openTaskItem.num);
          entries.push({
            id: `person-task:${actor.handle}:${openTaskItem.num}`,
            groupId: "people",
            groupLabel: t("webKeyboard.peopleGroup"),
            label: openTaskItem.title,
            keywords: [actor.handle, actor.name, taskId(openTaskItem.num)],
            category: "person-task",
            serverMatched: true,
            indent: true,
            icon: <StateRing state={ringState(openTaskItem)} size={14} />,
            hint: t(statusKey[openTaskItem.status]),
            render: (
              <>
                <span className="truncate">{openTaskItem.title}</span>
                <span className="ml-2 shrink-0 font-mono text-[12px] font-normal whitespace-nowrap text-text-3">
                  {taskId(openTaskItem.num)}
                </span>
              </>
            ),
            onSelect: run(() => openTask(openTaskItem.num)),
          });
        }
      }
    }

    // 6. Sync projects matching query (instant, never waits for search)
    if (trimmed) {
      for (const project of projects.list) {
        entries.push({
          id: `project:${project.slug}`,
          groupId: "projects",
          groupLabel: t("nav.projects"),
          label: project.name,
          keywords: [project.slug, t(tierKey[project.tier])],
          category: "project",
          icon: <Bead hue={projects.hue(project.slug)} />,
          hint: t(tierKey[project.tier]),
          onSelect: run(
            () =>
              void navigate({
                to: "/projekte/$slug",
                params: { slug: project.slug },
              }),
          ),
        });
      }
    }

    // 7. Destinations (all pages + Papierkorb + Alle views + Einstellungen)
    const goToLabel = t("webKeyboard.goToGroup");
    for (const item of allNav.filter((item) => visible(item.to))) {
      entries.push({
        id: `dest:${item.to}`,
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t(item.label),
        keywords:
          item.to === "/team"
            ? ["personen", "kollegen", "mitarbeiter", "leute", "people"]
            : item.to === "/verlauf"
              ? ["historie", "aktivität", "änderungen", "log", "history"]
              : item.to === "/backlog"
                ? ["später", "parken", "later"]
                : item.to === "/schluessel"
                  ? [
                      "keys",
                      "api",
                      "token",
                      "passwort",
                      "env",
                      "geheim",
                      "secrets",
                    ]
                  : undefined,
        category: "destination",
        icon: <item.icon size={14} />,
        shortcut: item.shortcut,
        onSelect: run(() => void navigate({ to: item.to })),
      });
    }
    // A place whose area is off is still findable: selecting it opens the
    // area switches in Einstellungen instead of a page that is not there.
    for (const item of allNav.filter((item) => !visible(item.to)))
      entries.push({
        // Same identity as the place itself: it is the place, still switched off.
        id: `dest:${item.to}`,
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t(item.label),
        keywords: ["bereich", "einschalten", "area", "enable"],
        category: "destination",
        icon: <item.icon size={14} />,
        hint: t("webKeyboard.areaOffHint"),
        onSelect: run(openSettings),
      });
    entries.push(
      {
        id: "dest:papierkorb",
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t("labels.statusTrash"),
        keywords: [
          "trash",
          "gelöscht",
          "weggeworfen",
          "müll",
          "wiederherstellen",
          "restore",
          "deleted",
        ],
        category: "destination",
        icon: <IconTrash size={14} />,
        onSelect: run(
          () =>
            void navigate({
              to: "/backlog",
              search: { tab: "papierkorb" },
            }),
        ),
      },
      {
        id: "dest:alle.list",
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t("webKeyboard.alleList"),
        category: "destination",
        icon: <IconAll size={14} />,
        shortcut: "alle.list",
        onSelect: run(
          () =>
            void navigate({
              to: "/alle",
              search: (previous) => ({ ...previous, ansicht: "list" }),
              resetScroll: false,
            }),
        ),
      },
      {
        id: "dest:alle.board",
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t("webKeyboard.alleBoard"),
        category: "destination",
        icon: <IconAll size={14} />,
        shortcut: "alle.board",
        onSelect: run(
          () =>
            void navigate({
              to: "/alle",
              search: (previous) => ({ ...previous, ansicht: "board" }),
              resetScroll: false,
            }),
        ),
      },
      {
        id: "dest:alle.table",
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t("webKeyboard.alleTable"),
        category: "destination",
        icon: <IconAll size={14} />,
        shortcut: "alle.table",
        onSelect: run(
          () =>
            void navigate({
              to: "/alle",
              search: (previous) => ({ ...previous, ansicht: "table" }),
              resetScroll: false,
            }),
        ),
      },
      {
        id: "dest:alle.graph",
        groupId: "destinations",
        groupLabel: goToLabel,
        label: t("webKeyboard.alleGraph"),
        category: "destination",
        icon: <IconAll size={14} />,
        shortcut: "alle.graph",
        onSelect: run(
          () =>
            void navigate({
              to: "/alle",
              search: (previous) => ({ ...previous, ansicht: "graph" }),
              resetScroll: false,
            }),
        ),
      },
    );

    // 8. Actions (Neue Aufgabe leads — never Timer starten!)
    const actionsLabel = t("webTasks.actions");
    entries.push({
      id: "action:new-task",
      groupId: "actions",
      groupLabel: actionsLabel,
      label: t("shell.newTask"),
      keywords: ["anlegen", "erstellen", "task", "capture", "create", "new"],
      category: "action",
      icon: <IconPlus size={14} />,
      shortcut: "newTask",
      onSelect: run(() =>
        shell.openComposer({
          ...(currentProject
            ? { project: currentProject.slug, side: currentProject.focus }
            : {}),
          instant: true,
        }),
      ),
    });
    if (timer) {
      entries.push({
        id: "action:timer-toggle",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: timer.entry ? t("webTasks.timerStop") : t("webTasks.timerStart"),
        keywords: ["zeit", "stoppuhr", "tracking", "time", "timer"],
        category: "action",
        icon: <IconClock size={14} />,
        shortcut: "time.toggle",
        onSelect: run(timer.entry ? timer.stop : timer.openStart),
      });
    }
    if (timer?.entry) {
      entries.push({
        id: "action:timer-switch",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.switchTimer"),
        keywords: ["zeit", "time", "timer", "switch"],
        category: "action",
        icon: <IconClock size={14} />,
        onSelect: run(timer.openStart),
      });
    }
    if (timer) {
      entries.push({
        id: "action:time-log",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webTasks.logTime"),
        keywords: [
          "stunden",
          "buchen",
          "zeit",
          "erfassen",
          "eintragen",
          "gestern",
          "hours",
          "log",
          "time",
        ],
        category: "action",
        icon: <IconClock size={14} />,
        onSelect: run(() =>
          timer.openLine(task ? `Z-${task.num} ` : undefined),
        ),
      });
    }
    if (ideas)
      entries.push({
        id: "action:idea",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.captureIdea"),
        keywords: ["ideen", "ideenboerse", "brainstorm", "funke", "idea"],
        category: "action",
        icon: <IconBulb size={14} />,
        shortcut: "idea.new",
        onSelect: run(openQuickIdea),
      });
    if (asse)
      entries.push({
        id: "action:win",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.captureWin"),
        keywords: ["asse", "lob", "anhaltspunkt", "win", "aces"],
        category: "action",
        icon: <IconFlag size={14} />,
        onSelect: run(() => shell.setWinCaptureOpen(true)),
      });
    entries.push({
      id: "action:project-new",
      groupId: "actions",
      groupLabel: actionsLabel,
      label: t("shell.newProject"),
      keywords: ["projekt", "project", "new"],
      category: "action",
      icon: <IconFolder size={14} />,
      onSelect: run(
        () => void navigate({ to: "/projekte", search: { neu: true } }),
      ),
    });
    if (wiki)
      entries.push({
        id: "action:doc-new",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.newWikiPageCmd"),
        keywords: ["wiki", "seite", "notiz", "page", "doc"],
        category: "action",
        icon: <IconWiki size={14} />,
        onSelect: run(
          () => void navigate({ to: "/wiki", search: { neu: true } }),
        ),
      });
    entries.push(
      {
        id: "action:agent-new",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.newAgentCmd"),
        keywords: ["mcp", "bot", "ki", "ai", "agent"],
        category: "action",
        icon: <IconUser size={14} />,
        onSelect: run(
          () => void navigate({ to: "/agents", search: { neu: true } }),
        ),
      },
      {
        id: "action:transcript",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.dropTranscriptCmd"),
        keywords: [
          "meeting",
          "protokoll",
          "datei",
          "sprachnotiz",
          "audio",
          "transcript",
        ],
        category: "action",
        icon: <IconTranscript size={14} />,
        shortcut: "transcript",
        onSelect: run(openTranscript),
      },
      {
        id: "action:shortcuts",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("webKeyboard.showShortcuts"),
        keywords: ["hilfe", "shortcuts", "tasten", "help", "keyboard"],
        category: "action",
        icon: <IconKeyboard size={14} />,
        shortcut: "help",
        onSelect: run(() => shell.setHelpOpen(true)),
      },
      {
        id: "action:rail",
        groupId: "actions",
        groupLabel: actionsLabel,
        label: t("shell.sidebarToggle"),
        keywords: ["rail", "sidebar", "einklappen", "collapse", "toggle"],
        category: "action",
        icon: <IconSidebar size={14} />,
        shortcut: "rail",
        onSelect: run(toggleRail),
      },
    );

    // 9. Account
    const accountLabel = t("shell.account");
    entries.push(
      {
        id: "account:settings",
        groupId: "account",
        groupLabel: accountLabel,
        label: t("shell.settings"),
        keywords: [
          "settings",
          "profil",
          "name",
          "kürzel",
          "ton",
          "sound",
          "language",
          "sprache",
        ],
        category: "destination",
        icon: <IconSettings size={14} />,
        onSelect: run(openSettings),
      },
      {
        id: "account:signout",
        groupId: "account",
        groupLabel: accountLabel,
        label: t("shell.signOut"),
        keywords: ["logout", "sign out"],
        category: "action",
        icon: <IconLogout size={14} />,
        onSelect: run(signOut),
      },
    );

    // 10. Server search hits (only when query is non-empty)
    if (trimmed && results) {
      const exactTaskNum = /^(?:z-)?(\d{1,10})$/i.exec(trimmed)?.[1];
      const exactIdeaNum = /^(?:i-)?(\d{1,10})$/i.exec(trimmed)?.[1];

      for (const hit of results.tasks) {
        if (shownPersonTaskNums.has(hit.num)) continue;
        const isIdMatch = exactTaskNum && Number(exactTaskNum) === hit.num;
        entries.push({
          id: `task:${hit.num}`,
          groupId: "tasks",
          groupLabel: t("webKeyboard.tasksGroup"),
          label: hit.title,
          keywords: [taskId(hit.num), String(hit.num)],
          category: isIdMatch ? "id-match" : "result",
          serverMatched: true,
          icon: <StateRing state={ringState(hit)} size={16} />,
          hint: t(statusKey[hit.status]),
          render: (
            <>
              <span className="truncate">{hit.title}</span>
              <span className="ml-2 shrink-0 font-mono text-[12px] font-normal whitespace-nowrap text-text-3">
                {taskId(hit.num)}
              </span>
            </>
          ),
          onSelect: run(() => openTask(hit.num)),
        });
      }

      for (const project of results.projects) {
        if (entries.some((e) => e.id === `project:${project.slug}`)) continue;
        entries.push({
          id: `project:${project.slug}`,
          groupId: "projects",
          groupLabel: t("nav.projects"),
          label: project.name,
          keywords: [project.slug],
          category: "project",
          serverMatched: true,
          icon: <Bead hue={projects.hue(project.slug)} />,
          hint: t(tierKey[project.tier]),
          onSelect: run(
            () =>
              void navigate({
                to: "/projekte/$slug",
                params: { slug: project.slug },
              }),
          ),
        });
      }

      for (const idea of ideas ? (results.ideas ?? []) : []) {
        const isIdMatch = exactIdeaNum && Number(exactIdeaNum) === idea.num;
        entries.push({
          id: `idea:${idea.num}`,
          groupId: "ideas",
          groupLabel: t("nav.ideas"),
          label: idea.title,
          keywords: [ideaId(idea.num)],
          category: isIdMatch ? "id-match" : "result",
          serverMatched: true,
          icon: <IconBulb size={14} />,
          hint: t(ideaStageKey[idea.stage]),
          render: (
            <>
              <span className="truncate">{idea.title}</span>
              <span className="ml-2 shrink-0 font-mono text-[12px] font-normal whitespace-nowrap text-text-3">
                {ideaId(idea.num)}
              </span>
            </>
          ),
          onSelect: run(
            () =>
              void navigate({
                to: "/ideen/$ref",
                params: { ref: ideaId(idea.num) },
              }),
          ),
        });
      }

      for (const asset of asse ? results.assets : []) {
        entries.push({
          id: `asset:${asset.id}`,
          groupId: "asse",
          groupLabel: t("nav.aces"),
          label: asset.title,
          category: "result",
          serverMatched: true,
          icon: <IconAsse size={14} />,
          onSelect: run(
            () =>
              void navigate({
                to: "/asse",
                search: { ass: asset.id },
              }),
          ),
        });
      }

      for (const win of asse ? results.wins : []) {
        entries.push({
          id: `win:${win.id}`,
          groupId: "asse",
          groupLabel: t("nav.aces"),
          label: win.title,
          category: "result",
          serverMatched: true,
          icon: <IconFlag size={14} />,
          onSelect: run(
            () =>
              void navigate({
                to: "/asse",
                search: { tab: "erfolge", erfolg: win.id },
              }),
          ),
        });
      }

      for (const doc of wiki ? results.docs : []) {
        entries.push({
          id: `doc:${doc.slug}`,
          groupId: "wiki",
          groupLabel: t("nav.wiki"),
          label: doc.title,
          keywords: [doc.slug],
          category: "result",
          serverMatched: true,
          icon: <IconWiki size={14} />,
          onSelect: run(
            () =>
              void navigate({
                to: "/wiki/$slug",
                params: { slug: doc.slug },
              }),
          ),
        });
      }
    }

    // Empty query: preserve our curated contextual group order!
    if (!trimmed) {
      const grouped = new Map<
        string,
        {
          id: string;
          label: string;
          truncate?: boolean;
          items: PaletteEntry[];
        }
      >();
      for (const entry of entries) {
        const existing = grouped.get(entry.groupId);
        if (existing) existing.items.push(entry);
        else
          grouped.set(entry.groupId, {
            id: entry.groupId,
            label: entry.groupLabel,
            truncate: entry.groupTruncate,
            items: [entry],
          });
      }
      return [...grouped.values()];
    }

    // Non-empty query: deterministic exact-first ranking across all groups.
    const scored = entries
      .map((entry, index) => ({
        entry,
        score: scorePaletteItem(entry, trimmed),
        index,
      }))
      .filter((item) => item.score > 0);

    const grouped = new Map<
      string,
      {
        id: string;
        label: string;
        truncate?: boolean;
        topScore: number;
        items: { entry: PaletteEntry; score: number; index: number }[];
      }
    >();

    for (const item of scored) {
      const existing = grouped.get(item.entry.groupId);
      if (existing) {
        existing.items.push(item);
        if (item.score > existing.topScore) existing.topScore = item.score;
      } else {
        grouped.set(item.entry.groupId, {
          id: item.entry.groupId,
          label: item.entry.groupLabel,
          truncate: item.entry.groupTruncate,
          topScore: item.score,
          items: [item],
        });
      }
    }

    return [...grouped.values()]
      .sort((a, b) => b.topScore - a.topScore)
      .map((g) => ({
        id: g.id,
        label: g.label,
        truncate: g.truncate,
        // Keep person-task items directly after their parent person while sorting others by score.
        items:
          g.id === "people"
            ? g.items.map((i) => i.entry)
            : [...g.items]
                .sort((a, b) => b.score - a.score || a.index - b.index)
                .map((i) => i.entry),
      }));
  }, [
    trimmed,
    currentProject,
    task,
    card,
    panelNum,
    t,
    language,
    recents,
    pathname,
    parsedDate,
    results,
    actors.list,
    me.id,
    projects,
    timer,
    visible,
    ideas,
    asse,
    wiki,
    actions,
    shell,
    navigate,
    openTask,
    signOut,
    tomorrowIso,
    close,
  ]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: scroll back to top whenever query changes
  useEffect(() => {
    listRef.current?.scrollTo({ top: 0 });
  }, [trimmed]);

  const visibleIds = useMemo(
    () => groups.flatMap((g) => g.items.map((item) => item.id)),
    [groups],
  );

  // Selection stability: never jump away from a visible selected item when async
  // hits stream in for the same query.
  const selectionRef = useRef<{
    query: string;
    id: string | null;
    userMoved: boolean;
  }>({
    query: "",
    id: visibleIds[0] ?? null,
    userMoved: false,
  });
  const [, setSelectionTick] = useState(0);

  const queryChanged = selectionRef.current.query !== trimmed;
  const activeId = chooseSelectedId({
    visibleIds,
    currentId: selectionRef.current.id,
    queryChanged,
    userMoved: selectionRef.current.userMoved,
  });
  selectionRef.current = {
    query: trimmed,
    id: activeId,
    userMoved: queryChanged ? false : selectionRef.current.userMoved,
  };

  return (
    <Command
      label={t("webKeyboard.commandsAndSearch")}
      loop
      shouldFilter={false}
      value={activeId ?? ""}
      onValueChange={(next) => {
        if (!visibleIds.includes(next) || next === selectionRef.current.id)
          return;
        selectionRef.current = {
          query: trimmed,
          id: next,
          userMoved: true,
        };
        setSelectionTick((n) => n + 1);
      }}
    >
      <div className="flex items-center gap-3.5 border-b border-line px-5">
        <IconSearch size={19} className="shrink-0 text-text-2" />
        <Command.Input
          autoFocus
          value={query}
          onValueChange={setQuery}
          enterKeyHint="go"
          placeholder={t("webKeyboard.placeholder")}
          data-own-size
          className="h-[60px] min-w-0 flex-1 bg-transparent text-[18px] font-medium text-text outline-none placeholder:font-normal placeholder:text-text-3"
        />
        <button
          type="button"
          aria-pressed={includeArchived}
          onClick={() => setIncludeArchived((v) => !v)}
          className={`press shrink-0 rounded-full px-2.5 py-1 text-[12px] font-medium transition-colors ${
            includeArchived
              ? "bg-strom/20 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.5)]"
              : "bg-fill-1 text-text-3 hover-fine:text-text-2"
          }`}
        >
          {t("webKeyboard.includeArchive")}
        </button>
        <Kbd keys={["Esc"]} className="max-sm:hidden" />
      </div>
      <Command.List
        ref={listRef}
        className="scroll-fade max-h-[min(460px,58dvh)] scroll-py-2 overflow-y-auto overscroll-contain p-2"
      >
        {visibleIds.length === 0 && (
          <Command.Empty className="px-3 py-8 text-center text-meta text-text-2">
            {t("webTasks.nothingFound")}
          </Command.Empty>
        )}
        {groups.map((section) => (
          <Command.Group
            key={section.id}
            heading={section.label}
            className={cx(
              groupClass,
              section.truncate &&
                "[&_[cmdk-group-heading]]:truncate [&_[cmdk-group-heading]]:normal-case [&_[cmdk-group-heading]]:tracking-normal",
            )}
          >
            {section.items.map((entry) => (
              <ItemRow key={entry.id} entry={entry} value={entry.id} />
            ))}
          </Command.Group>
        ))}
      </Command.List>
      <div className="flex h-10 items-center gap-4 border-t border-line px-5 text-[12.5px] text-text-3 max-sm:hidden">
        <span className="flex items-center gap-1.5">
          <Kbd keys={["↑"]} />
          <Kbd keys={["↓"]} /> {t("webKeyboard.footerSelect")}
        </span>
        <span className="flex items-center gap-1.5">
          <Kbd keys={["↵"]} /> {t("webKeyboard.footerOpen")}
        </span>
      </div>
    </Command>
  );
}

function recentToEntry(
  recent: RecentPlace,
  t: Translate,
  projects: ReturnType<typeof useProjects>,
  navigate: ReturnType<typeof useNavigate>,
  openTask: ReturnType<typeof useOpenTask>,
  run: (fn: () => void) => () => void,
): PaletteEntry | null {
  const recentLabel = t("webKeyboard.recentGroup");
  switch (recent.kind) {
    case "page": {
      const nav = allNav.find((item) => item.to === recent.to);
      if (!nav) return null;
      return {
        id: `recent:${recent.id}`,
        groupId: "recents",
        groupLabel: recentLabel,
        label: t(nav.label),
        category: "destination",
        icon: <nav.icon size={14} />,
        shortcut: nav.shortcut,
        onSelect: run(() => void navigate({ to: nav.to })),
      };
    }
    case "project": {
      const project = projects.bySlug.get(recent.slug);
      if (!project) return null;
      return {
        id: `recent:${recent.id}`,
        groupId: "recents",
        groupLabel: recentLabel,
        label: project.name,
        category: "project",
        icon: <Bead hue={projects.hue(project.slug)} />,
        hint: t(tierKey[project.tier]),
        onSelect: run(
          () =>
            void navigate({
              to: "/projekte/$slug",
              params: { slug: project.slug },
            }),
        ),
      };
    }
    case "task":
      return {
        id: `recent:${recent.id}`,
        groupId: "recents",
        groupLabel: recentLabel,
        label: recent.label,
        category: "result",
        icon: <IconClock size={14} />,
        hint: taskId(recent.num),
        onSelect: run(() => openTask(recent.num)),
      };
    case "doc":
      return {
        id: `recent:${recent.id}`,
        groupId: "recents",
        groupLabel: recentLabel,
        label: recent.label,
        category: "result",
        icon: <IconWiki size={14} />,
        hint: t("nav.wiki"),
        onSelect: run(
          () =>
            void navigate({
              to: "/wiki/$slug",
              params: { slug: recent.slug },
            }),
        ),
      };
    case "idea":
      return {
        id: `recent:${recent.id}`,
        groupId: "recents",
        groupLabel: recentLabel,
        label: recent.label,
        category: "result",
        icon: <IconBulb size={14} />,
        hint: t("webKeyboard.ideaHint"),
        onSelect: run(
          () =>
            void navigate({
              to: "/ideen/$ref",
              params: { ref: recent.ref },
            }),
        ),
      };
  }
}
