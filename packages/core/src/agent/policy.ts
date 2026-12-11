import type { ManifestEntry } from "../contract.ts";
import { taskNumsIn } from "../ops/fields.ts";
import { datesInText } from "../time/parse-date.ts";
import type { AuthorizedWrite, DirectOp } from "./authorize.ts";

/**
 * How the agent may carry out one operation for the person it works for.
 *
 * - read:     run as the requester.
 * - direct:   one of the requester's verified commands of this turn; the
 *             command (not the model's arguments) runs as the requester, with undo.
 * - delegate: inferred; run as the requester's agent actor, so the server's
 *             agent guards apply (drafts, suggestions, agent comments).
 * - propose:  inferred change of state; waits for an approve/decline click.
 *             `asDelegate`: the click runs it as the agent actor, not the human.
 * - confirm:  destructive or far-reaching; waits for a confirmation click.
 * - refuse:   not available to the agent at all.
 */
export type Decision =
  | { mode: "read" | "delegate" }
  /** entry: the verified command this write runs and uses up. */
  | { mode: "direct"; entry: number }
  | { mode: "propose"; asDelegate?: boolean }
  | { mode: "confirm"; reason: string; entry?: number }
  | { mode: "refuse"; reason: string };

/**
 * A verified authorisation entry: the complete input code built from the
 * requester's message alone. This is what a direct write runs.
 */
export type Command = { op: DirectOp; input: Record<string, unknown> };

export type TaskFacts = { num: number; weight: string; status: string };
export type PersonFacts = { handle: string; name: string };
export type TurnFacts = {
  /** The requester's own words in this turn. Thread text, files and tool results never count. */
  request: string;
  requester: PersonFacts;
  /** Verified commands by authorisation entry; null: the entry authorises nothing. */
  commands: (Command | null)[];
  /** Entries already used by a write of this turn (read from the receipts). */
  used: number[];
  /** Writes carried out in this turn, direct and delegated. */
  writes: number;
};

export const maxWritesPerTurn = 3;

// Operations the agent never gets: identity, tokens, maintenance, raw ingest,
// a browser's push devices, a runner's leases.
const refused = new Set([
  "area.set",
  "area.list",
  "actor.update",
  "person.remove",
  "agent.delete",
  "project.delete",
  "client.delete",
  "time.import_revert",
  "agent.create",
  "token.create",
  "token.list",
  "token.revoke",
  "invite.create",
  "invite.list",
  "invite.resend",
  "invite.withdraw",
  "sweep",
  "source.ingest",
  "source.retry",
  "source.voice",
  "source.transcribe",
  "push.list",
  "push.subscribe",
  "push.unsubscribe",
  "push.test",
  "run.start",
  "run.heartbeat",
  "run.finish",
]);
// Far-reaching even when asked for explicitly: one click to confirm. Operations
// the registry marks destructive are confirmed anyway.
const alwaysConfirm = new Set([
  "task.restore",
  "task.reject",
  "project.create",
  "project.update",
  "project.status",
  "project.restore",
  "doc.create",
  "doc.update",
  "doc.edit",
  "doc.move",
  "doc.restore",
]);

export function agentMayUse(op: ManifestEntry) {
  return (
    !refused.has(op.name) &&
    !/^(?:key\.|request\.|secret\.|agent\.(?:profile|action-policy)$)/.test(
      op.name,
    )
  );
}

/** What a mention of someone outside Zack becomes; it never resolves to anyone. */
export const unresolvedMention = "@(unbekannt)";

// The one documented normalisation: case and whitespace. No accent or
// compatibility folding, so "schon" never matches "schön".
const said = (text: string) => text.toLowerCase().replace(/\s+/g, " ").trim();
const quote = (text: string) => text.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
const pattern = (text: string) =>
  text.trim().split(/\s+/).filter(Boolean).map(quote).join("\\s+");

// A mention in the message: a Zack handle, or someone outside Zack.
const mention = /@\(unbekannt\)|(?<![\p{L}\p{N}_.@-])@[a-z0-9][a-z0-9-]*/gu;
/**
 * The exact span of the message a dictated value stands for, or nothing. It is
 * found in the message as written; a span never crosses or contains a mention.
 */
export function span(request: string, value: string) {
  const body = pattern(value);
  if (!body) return undefined;
  // Mentions are located in the whole message: a span may not touch one,
  // not even from the inside ("unbekannt" out of "@(unbekannt)").
  const mentions = [...request.matchAll(mention)].map((found) => ({
    from: found.index,
    to: found.index + found[0].length,
  }));
  for (const match of request.matchAll(new RegExp(body, "giu"))) {
    const end = match.index + match[0].length;
    if (!mentions.some(({ from, to }) => match.index < to && from < end))
      return match[0];
  }
  return undefined;
}
/** Whether a word or phrase stands on its own in the message. */
function word(request: string, value: string) {
  const body = pattern(value);
  return (
    !!body &&
    new RegExp(`(?<![\\p{L}\\p{N}_@-])${body}(?![\\p{L}\\p{N}_-])`, "iu").test(
      request,
    )
  );
}

/** Canonical names a value can resolve to: active humans, open projects. */
export type Refs = {
  people: PersonFacts[];
  projects: { slug: string; name: string }[];
};
export const noRefs: Refs = { people: [], projects: [] };

/**
 * The handle of a person named in the message: an `@handle` written there, or
 * a name or handle written there that fits exactly one active human.
 */
export function resolvePerson(
  request: string,
  given: string,
  refs: Refs,
): string | undefined {
  const value = given.trim();
  if (value.startsWith("@")) {
    const handle = value.slice(1);
    if (!/^[a-z0-9][a-z0-9-]{0,79}$/.test(handle)) return undefined;
    if (
      !new RegExp(
        `(?<![\\p{L}\\p{N}_@-])@${quote(handle)}(?![\\p{L}\\p{N}_-])`,
        "u",
      ).test(request)
    )
      return undefined;
    const found = refs.people.filter((person) => person.handle === handle);
    return found.length === 1 ? found[0].handle : undefined;
  }
  if (!word(request, value))
    // Written as a mention: the same handle check as above.
    return /^[a-z0-9][a-z0-9-]{0,79}$/.test(value)
      ? resolvePerson(request, `@${value}`, refs)
      : undefined;
  const key = said(value);
  const found = new Set(
    refs.people
      .filter(
        (person) =>
          person.handle === key ||
          said(person.name) === key ||
          said(person.name.split(/\s+/)[0] ?? "") === key,
      )
      .map((person) => person.handle),
  );
  return found.size === 1 ? [...found][0] : undefined;
}
/** The slug of a project named in the message by its exact slug or name. */
export function resolveProject(request: string, given: string, refs: Refs) {
  if (!word(request, given)) return undefined;
  const key = said(given);
  const found = refs.projects.filter(
    (project) => project.slug === key || said(project.name) === key,
  );
  return found.length === 1 ? found[0].slug : undefined;
}

// Enumerated values derive from words in the message through these tables.
const statusWords: Record<string, string[]> = {
  done: [
    "erledigt",
    "fertig",
    "abgeschlossen",
    "abschließen",
    "schließ",
    "schließe",
    "schließen",
    "done",
  ],
  doing: ["in arbeit", "anfangen", "angefangen", "fange", "starte", "doing"],
  todo: ["to-do", "todo", "zu erledigen"],
  backlog: ["backlog"],
  review: ["zur freigabe", "in review", "review"],
  trash: [
    "papierkorb",
    "löschen",
    "lösch",
    "lösche",
    "wegwerfen",
    "wirf",
    "weg",
  ],
};
const priorityWords: Record<string, string[]> = {
  high: [
    "hoch",
    "hohe",
    "hoher",
    "dringend",
    "dringende",
    "dringenden",
    "wichtig",
    "wichtige",
    "high",
  ],
  mid: ["mittel", "mittlere", "normal", "normale", "mid"],
  low: ["niedrig", "niedrige", "unwichtig", "low"],
};
const weightWords: Record<string, string[]> = {
  big: ["groß", "große", "gross", "grosse", "big"],
  hard: ["schwer", "schwere", "schwierig", "schwierige", "hard"],
  easy: ["leicht", "leichte", "klein", "kleine", "einfach", "einfache", "easy"],
};
const kindWords: Record<string, string[]> = {
  blocks: ["blockiert", "blockt", "blockieren", "blocks"],
  relates: [
    "verknüpf",
    "verknüpfe",
    "verknüpfen",
    "hängt zusammen",
    "bezieht sich",
    "verwandt",
    "relates",
  ],
};
const fromTable = (
  table: Record<string, string[]>,
  value: string,
  request: string,
) => !!table[value]?.some((phrase) => word(request, phrase));

/** Every date the message's own words can mean, relative to `today`. */
export function datesIn(request: string, today: string) {
  return datesInText(request, today);
}

// Per operation: the entry fields it needs and the ones it may carry.
const shapes: Record<
  DirectOp,
  { required: (keyof AuthorizedWrite)[]; optional: (keyof AuthorizedWrite)[] }
> = {
  "task.create": {
    required: ["title"],
    optional: ["body", "assignee", "priority", "weight", "dueOn", "project"],
  },
  "task.update": {
    required: [],
    optional: ["priority", "weight", "dueOn", "project"],
  },
  "task.status": { required: ["status"], optional: ["note"] },
  "task.assign": { required: ["assignee"], optional: [] },
  "task.claim": { required: [], optional: [] },
  "task.decline": { required: [], optional: ["reason"] },
  "task.block": { required: ["text"], optional: [] },
  "task.unblock": { required: [], optional: [] },
  "task.link": { required: ["to", "kind"], optional: [] },
  "comment.add": { required: ["text"], optional: [] },
};
const entryFields = [
  "title",
  "body",
  "text",
  "note",
  "reason",
  "assignee",
  "status",
  "priority",
  "weight",
  "dueOn",
  "project",
  "to",
  "kind",
] as const;

// A link runs to the next blank, so nothing written inside one ("…/a(Z-12)")
// is left over to be read as a task number.
const urls = /https?:\/\/[^\s<>]+/giu;
/**
 * Task numbers written in the message: "Z-12" written out, or a task link on
 * this Zack instance's own origin ("<origin>/?t=12"). Other URLs never count.
 */
function taskNumbers(request: string, appUrl?: string) {
  const numbers = new Set(taskNumsIn(request.replace(urls, " ")));
  const origin = appUrl ? new URL(appUrl).origin : undefined;
  for (const [found] of request.matchAll(urls)) {
    // Punctuation after a link belongs to the sentence, not to the link.
    const raw = found.replace(/[)\].,;:!?'"]+$/u, "");
    const url = URL.canParse(raw) ? new URL(raw) : undefined;
    const num = url?.searchParams.get("t");
    if (
      origin &&
      url?.origin === origin &&
      url.pathname === "/" &&
      num &&
      /^\d{1,9}$/.test(num)
    )
      numbers.add(Number(num));
  }
  return numbers;
}

/**
 * Checks one authorisation entry against the requester's message and builds
 * the complete operation input from it. Any check failing: null, the entry
 * authorises nothing.
 */
export function verifyEntry(
  entry: AuthorizedWrite,
  context: {
    request: string;
    requester: PersonFacts;
    today: string;
    refs: Refs;
    /** This Zack instance's public URL: only its task links name a task. */
    appUrl?: string;
  },
): Command | null {
  const shape = shapes[entry.op];
  if (!shape) return null;
  // Dictated spans and task numbers are read from the message as written.
  // For names and words, a mention of someone outside Zack is no name at all.
  const written = context.request;
  const request = written.split(unresolvedMention).join(" | ");
  const { refs } = context;
  for (const field of entryFields) {
    const present = entry[field] !== null && entry[field] !== undefined;
    if (shape.required.includes(field) && !present) return null;
    if (present && ![...shape.required, ...shape.optional].includes(field))
      return null;
  }
  const numbers = taskNumbers(written, context.appUrl);
  if (entry.op === "task.create") {
    if (entry.task !== null) return null;
  } else if (entry.task === null || !numbers.has(entry.task)) return null;
  const text = (value: string | null) =>
    value === null ? undefined : span(written, value);
  const input: Record<string, unknown> =
    entry.op === "task.create" ? {} : { id: entry.task };
  for (const field of ["title", "body", "text", "reason"] as const) {
    if (entry[field] === null) continue;
    const value = text(entry[field]);
    if (!value) return null;
    input[field] = value;
  }
  if (entry.assignee !== null) {
    const handle = resolvePerson(request, entry.assignee, refs);
    if (!handle) return null;
    input.assignee = handle;
  }
  if (entry.project !== null) {
    const slug = resolveProject(request, entry.project, refs);
    if (!slug) return null;
    input.project = slug;
  }
  if (entry.status !== null) {
    if (!fromTable(statusWords, entry.status, request)) return null;
    input.status = entry.status;
  }
  if (entry.priority !== null) {
    if (!fromTable(priorityWords, entry.priority, request)) return null;
    input.priority = entry.priority;
  }
  if (entry.weight !== null) {
    if (!fromTable(weightWords, entry.weight, request)) return null;
    input.weight = entry.weight;
  }
  if (entry.kind !== null) {
    if (!fromTable(kindWords, entry.kind, request)) return null;
    input.kind = entry.kind;
  }
  if (entry.dueOn !== null) {
    if (!datesIn(request, context.today).has(entry.dueOn)) return null;
    input.dueOn = entry.dueOn;
  }
  if (entry.to !== null) {
    if (!numbers.has(entry.to) || entry.to === entry.task) return null;
    input.to = entry.to;
  }
  if (entry.op === "task.update" && Object.keys(input).length < 2) return null;
  if (entry.op === "task.status") {
    if (entry.note !== null && entry.status !== "done") return null;
    if (entry.status === "done") {
      // The evidence line is set by code: the person's own words, or a plain record.
      const note = text(entry.note);
      if (entry.note !== null && !note) return null;
      input.note = note
        ? note.replace(/\s+/g, " ").trim()
        : `In Slack von @${context.requester.handle} als erledigt gemeldet.`;
    }
  }
  if (entry.op === "task.create")
    // Nothing is left to the operation's defaults. Nobody named: it is the
    // requester's own task, as in Zack itself.
    Object.assign(input, {
      body: input.body ?? null,
      assignee: input.assignee ?? context.requester.handle,
      priority: input.priority ?? "mid",
      weight: input.weight ?? "easy",
      dueOn: input.dueOn ?? null,
      project: input.project ?? null,
      side: null,
      options: null,
      tags: [],
      status: "todo",
    });
  return { op: entry.op, input };
}

function taskNumber(value: unknown) {
  const num = Number(String(value ?? "").replace(/^z-/i, ""));
  return Number.isInteger(num) && num > 0 ? num : undefined;
}
// The model's arguments only select a command; these never matter.
const selectorIgnored = new Set(["note", "confirmed"]);
function sameValue(key: string, given: unknown, expected: unknown) {
  if (key === "id" || key === "to")
    return (
      taskNumber(given) !== undefined &&
      taskNumber(given) === taskNumber(expected)
    );
  if (given === null || expected === null) return given === expected;
  if (key === "assignee" && typeof given === "string")
    return given.replace(/^@/, "") === expected;
  if (typeof given === "string" && typeof expected === "string")
    return said(given) === said(expected);
  return JSON.stringify(given) === JSON.stringify(expected);
}

/**
 * The unused command the model's call selects: same operation, and every value
 * the model gave equal to the command's. -1: none; the call is inferred.
 */
export function select(
  op: string,
  input: Record<string, unknown>,
  facts: TurnFacts,
) {
  return facts.commands.findIndex(
    (command, index) =>
      !!command &&
      !facts.used.includes(index) &&
      command.op === op &&
      Object.entries(input).every(
        ([key, value]) =>
          value === undefined ||
          selectorIgnored.has(key) ||
          (key in command.input && sameValue(key, value, command.input[key])),
      ) &&
      (op === "task.create" || input.id !== undefined),
  );
}

export function decide(
  op: ManifestEntry,
  input: Record<string, unknown>,
  facts: TurnFacts,
  task?: TaskFacts,
): Decision {
  if (refused.has(op.name))
    return { mode: "refuse", reason: "Das geht über Slack nicht." };
  if (op.kind === "read") return { mode: "read" };
  if (op.kind === "destructive" || alwaysConfirm.has(op.name))
    return { mode: "confirm", reason: "Weitreichende Änderung." };
  const found = select(op.name, input, facts);
  const entry = found >= 0 ? found : undefined;
  if (op.name === "task.status" && input.status === "trash")
    return { mode: "confirm", reason: "Aufgabe in den Papierkorb.", entry };
  const closing =
    (op.name === "task.status" && input.status === "done") ||
    (op.name === "task.approve" && task?.status === "review");
  if (closing && task?.weight === "big")
    return { mode: "confirm", reason: "Große Aufgabe abschließen.", entry };
  const over = facts.writes >= maxWritesPerTurn;
  if (entry !== undefined)
    return over
      ? {
          mode: "confirm",
          reason: "Mehr als drei Änderungen in einer Anfrage.",
          entry,
        }
      : { mode: "direct", entry };
  // Inferred: the server's agent guards make these drafts, suggestions or agent comments.
  const prose = Object.keys(input).every((key) =>
    ["id", "title", "body"].includes(key),
  );
  const delegated =
    op.name === "task.create" ||
    op.name === "comment.add" ||
    (op.name === "task.update" && prose);
  if (delegated)
    return over ? { mode: "propose", asDelegate: true } : { mode: "delegate" };
  return { mode: "propose" };
}

/** Operations whose decision depends on the current task (weight, status). */
export function needsTaskFacts(name: string) {
  return name === "task.status" || name === "task.approve";
}

/** Operations whose effect depends on the task's status: a click expects it unchanged. */
export const stateful = new Set([
  "task.approve",
  "task.reject",
  "task.status",
  "task.claim",
  "task.decline",
  "task.restore",
]);
