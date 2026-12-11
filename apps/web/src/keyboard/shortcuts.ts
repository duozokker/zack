import type { PlainKey } from "@zack/i18n";

export type ShortcutGroup =
  | "general"
  | "navigation"
  | "list"
  | "selection"
  | "task"
  | "inbox"
  | "wiki"
  | "projectsAgents";

/**
 * The one list of keyboard shortcuts. Handlers, the `?` overlay, the command
 * palette and menu hints all read from here, so a key is defined once.
 *
 * `keys` uses tinykeys syntax: `"g h"` is a sequence, `"$mod+k"` is Ctrl/⌘+K,
 * `"[Shift]+?"` tolerates Shift (needed for symbols on German and US layouts).
 */
export type ShortcutDef = {
  keys: readonly string[];
  label: PlainKey;
  group: ShortcutGroup;
  /** Also fires while typing in an input. */
  inInputs?: boolean;
  /** Fires repeatedly while the key is held. */
  repeat?: boolean;
};

export const shortcuts = {
  palette: {
    keys: ["$mod+k"],
    label: "webKeyboard.commandsAndSearch",
    group: "general",
    inInputs: true,
  },
  newTask: { keys: ["c"], label: "shell.newTask", group: "general" },
  "idea.new": {
    keys: ["i"],
    label: "webKeyboard.captureIdea",
    group: "general",
  },
  search: { keys: ["[Shift]+/"], label: "shell.search", group: "general" },
  help: { keys: ["[Shift]+?"], label: "shell.shortcuts", group: "general" },
  undo: { keys: ["$mod+z", "z"], label: "webUi.undo", group: "general" },
  rail: { keys: ["["], label: "webKeyboard.railShort", group: "general" },
  close: {
    keys: ["Escape"],
    label: "common.close",
    group: "general",
    inInputs: true,
  },

  "time.toggle": {
    keys: ["Shift+T"],
    label: "webKeyboard.timerToggle",
    group: "general",
  },
  "nav.zeit": { keys: ["g z"], label: "nav.time", group: "navigation" },
  "nav.heute": { keys: ["g h"], label: "nav.today", group: "navigation" },
  "nav.inbox": { keys: ["g i"], label: "nav.inbox", group: "navigation" },
  "nav.pinnwand": { keys: ["g n"], label: "nav.pinboard", group: "navigation" },
  "nav.backlog": { keys: ["g b"], label: "nav.backlog", group: "navigation" },
  "nav.projekte": { keys: ["g p"], label: "nav.projects", group: "navigation" },
  "nav.asse": { keys: ["g s"], label: "nav.aces", group: "navigation" },
  "nav.alle": { keys: ["g a"], label: "nav.all", group: "navigation" },
  "nav.ideen": { keys: ["g d"], label: "nav.ideas", group: "navigation" },
  "nav.team": { keys: ["g t"], label: "nav.team", group: "navigation" },
  "nav.wiki": { keys: ["g w"], label: "nav.wiki", group: "navigation" },
  "nav.verlauf": { keys: ["g v"], label: "nav.history", group: "navigation" },
  "nav.agents": { keys: ["g k"], label: "nav.agents", group: "navigation" },

  "list.copySelection": {
    keys: ["$mod+c"],
    label: "desktopTaskDetail.copyId",
    group: "selection",
  },
  "list.selectAll": {
    keys: ["$mod+a"],
    label: "taskSelection.all",
    group: "selection",
  },
  "list.extendDown": {
    keys: ["Shift+J", "Shift+ArrowDown"],
    label: "taskSelection.extendDown",
    group: "selection",
    repeat: true,
  },
  "list.extendUp": {
    keys: ["Shift+K", "Shift+ArrowUp"],
    label: "taskSelection.extendUp",
    group: "selection",
    repeat: true,
  },
  "list.deleteSelection": {
    keys: ["Delete", "Backspace"],
    label: "webTasks.toTrash",
    group: "selection",
  },
  "list.down": {
    keys: ["j", "ArrowDown"],
    label: "webKeyboard.nextTask",
    group: "list",
    repeat: true,
  },
  "list.up": {
    keys: ["k", "ArrowUp"],
    label: "webKeyboard.prevTask",
    group: "list",
    repeat: true,
  },
  "list.open": { keys: ["Enter"], label: "webKeyboard.open", group: "list" },
  "list.left": {
    keys: ["ArrowLeft"],
    label: "webKeyboard.prevColumn",
    group: "list",
  },
  "list.right": {
    keys: ["ArrowRight"],
    label: "webKeyboard.nextColumn",
    group: "list",
  },

  "task.done": { keys: ["x"], label: "labels.statusDone", group: "task" },
  "task.start": { keys: ["s"], label: "webTasks.start", group: "task" },
  "task.backlog": { keys: ["b"], label: "webTasks.toBacklog", group: "task" },
  "task.assign": { keys: ["a"], label: "webKeyboard.assign", group: "task" },
  "task.priority": { keys: ["p"], label: "webViews.priority", group: "task" },
  "task.project": {
    keys: ["[Shift]+#"],
    label: "labels.fieldProject",
    group: "task",
  },
  "task.plan": {
    keys: ["d"],
    label: "webKeyboard.scheduleForDay",
    group: "task",
  },
  "task.today": { keys: ["h"], label: "webTasks.moveToToday", group: "task" },
  "task.extend": { keys: ["v"], label: "webKeyboard.extend", group: "task" },
  "task.drop": { keys: ["w"], label: "webTasks.dropTask", group: "task" },
  "task.moveLeft": {
    keys: ["Shift+ArrowLeft"],
    label: "webKeyboard.movePrevColumn",
    group: "task",
  },
  "task.moveRight": {
    keys: ["Shift+ArrowRight"],
    label: "webKeyboard.moveNextColumn",
    group: "task",
  },
  "task.answer": {
    keys: ["1", "2", "3", "4"],
    label: "webKeyboard.pickAnswerOption",
    group: "task",
  },

  "inbox.option": {
    keys: ["1", "2", "3", "4"],
    label: "webKeyboard.pickCardOption",
    group: "inbox",
  },
  "inbox.decide": {
    keys: ["ArrowRight", "ArrowLeft"],
    label: "webKeyboard.inboxDecide",
    group: "inbox",
  },
  "inbox.move": {
    keys: ["ArrowDown", "j", "ArrowUp", "k"],
    label: "webKeyboard.inboxMove",
    group: "inbox",
  },
  "inbox.card": {
    keys: ["Enter", "d", "r", "o", "f"],
    label: "webKeyboard.inboxCard",
    group: "inbox",
  },

  "alle.list": {
    keys: ["g l"],
    label: "webKeyboard.alleList",
    group: "navigation",
  },
  "alle.board": {
    keys: ["g o"],
    label: "webKeyboard.alleBoard",
    group: "navigation",
  },
  "alle.table": {
    keys: ["g e"],
    label: "webKeyboard.alleTable",
    group: "navigation",
  },
  "alle.graph": {
    keys: ["g r"],
    label: "webKeyboard.alleGraph",
    group: "navigation",
  },
  "agent.new": {
    keys: ["n"],
    label: "webKeyboard.newAgentHint",
    group: "projectsAgents",
  },

  "project.new": {
    keys: ["Shift+N"],
    label: "webKeyboard.newProjectHint",
    group: "projectsAgents",
  },
  "project.tab": {
    keys: ["1", "2", "3"],
    label: "webKeyboard.projectTabs",
    group: "list",
  },
  "timeline.zoomIn": {
    keys: ["[Shift]++", "="],
    label: "webKeyboard.timelineZoomIn",
    group: "list",
  },
  "timeline.zoomOut": {
    keys: ["-"],
    label: "webKeyboard.timelineZoomOut",
    group: "list",
  },

  transcript: {
    keys: ["t"],
    label: "webKeyboard.dropTranscript",
    group: "general",
  },
  "wiki.new": {
    keys: ["n"],
    label: "webKeyboard.newWikiPage",
    group: "wiki",
  },
  "wiki.save": {
    keys: ["$mod+s"],
    label: "webKeyboard.saveNow",
    group: "wiki",
    inInputs: true,
  },
  "wiki.move": {
    keys: [
      "$mod+Shift+ArrowUp",
      "$mod+Shift+ArrowDown",
      "$mod+Shift+ArrowRight",
      "$mod+Shift+ArrowLeft",
    ],
    label: "webKeyboard.wikiMove",
    group: "wiki",
  },
} as const satisfies Record<string, ShortcutDef>;

export const alleViews = ["list", "board", "table", "graph"] as const;
export type AlleView = (typeof alleViews)[number];

export type ShortcutId = keyof typeof shortcuts;

const names: Record<string, string> = {
  ArrowDown: "↓",
  ArrowUp: "↑",
  ArrowLeft: "←",
  ArrowRight: "→",
  Enter: "Enter",
  Escape: "Esc",
};

/** Key caps for display, e.g. `[["G", "H"]]` or `[["⌘", "K"]]`. */
export function keyCaps(id: ShortcutId, mac: boolean): string[][] {
  return shortcuts[id].keys.map((binding) =>
    binding.split(" ").map((press) => {
      const parts = press.split(/(?<=\w|\])\+/);
      const key = parts.pop() ?? "";
      const mods = parts
        .filter((part) => !part.startsWith("["))
        // i18n-ignore: keycap label
        .map((part) => (part === "$mod" ? (mac ? "⌘" : "Ctrl") : part));
      const cap = names[key] ?? (key.length === 1 ? key.toUpperCase() : key);
      return [...mods, cap].join(mac ? "" : "+");
    }),
  );
}

/** Handle the platform Copy command for a selected task. Native copy events
 * supply the writable clipboard for keyboard and browser-menu activation. */
export function bindTaskCopy(
  task: { num: number; title: string } | { num: number; title: string }[],
  copied: () => void,
) {
  function copy(event: ClipboardEvent) {
    if (
      !event.clipboardData ||
      event.defaultPrevented ||
      window.getSelection()?.toString()
    )
      return;
    if (
      event.target instanceof HTMLElement &&
      (event.target.isContentEditable ||
        event.target.closest(
          "input,textarea,select,[role=combobox],[role=menu]",
        ))
    )
      return;
    const links = (Array.isArray(task) ? task : [task]).map((item) => {
      const url = new URL(location.href);
      url.searchParams.set("t", String(item.num));
      const link = document.createElement("a");
      link.href = url.href;
      link.textContent = taskReference(item);
      return link;
    });
    event.clipboardData.setData(
      "text/plain",
      links.map((link) => `${link.textContent} ${link.href}`).join("\n"),
    );
    event.clipboardData.setData(
      "text/html",
      links.map((link) => link.outerHTML).join("<br>"),
    );
    event.preventDefault();
    copied();
  }
  document.addEventListener("copy", copy, Array.isArray(task));
  return () => document.removeEventListener("copy", copy, Array.isArray(task));
}

export function taskReference(task: { num: number; title: string }) {
  return `Z-${task.num} ${task.title}`;
}
