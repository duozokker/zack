/**
 * Which Inbox rows are one card, and whether that card waits for its person.
 *
 * The one place that answers both questions. The server stamps every
 * `inbox.list` row with its `card` and `role`; the web pile, its header, the
 * rail and the app badge, the push badge, and Slack's digest all count with
 * `waitingCards`, so every number a person sees equals the cards in their
 * pile.
 *
 * A blocker waits for this person: a decision, an answer, an approval, work
 * handed to them. A record ("Notiert") blocks nobody and can only be taken
 * note of: an agent's note on its own work (records.ts), an informational
 * notice, a time reminder, a settled wiki digest, a request that is answered,
 * withdrawn, returned, decided elsewhere or that the person can only
 * acknowledge. Keys follow the same rule: a key request is an approval
 * request, a blocker while it waits for this person and a record once
 * granted, declined, withdrawn or expired; the note that a grant ended
 * (`key_ended`, what was fetched) is a record of its own, like
 * `agent_connected`. A meeting is one card whose proposals live on the
 * meeting entry: a blocker while any wait for this person, else a record.
 *
 * Pure and free of database imports, so the browser loads the same file.
 */

export type InboxRole = "blocker" | "record";

/** What a row says about itself; `inbox.list` rows carry all of it. */
export type InboxRowFacts = {
  id: string;
  kind: string;
  action?: string | null;
  reviewAreas?: boolean | null;
  taskId?: string | null;
  task?: number | null;
  requestId?: string | null;
  commentId?: string | null;
  experimentId?: string | null;
  ideaId?: string | null;
  idea?: number | null;
  ideaCommentId?: string | null;
  portfolioSuggestionId?: string | null;
  week?: string | null;
  memoryDigestId?: string | null;
  /** A meeting's card: whether Zack asks to read it, how many proposals wait. */
  meetingId?: string | null;
  meetingState?: string | null;
  meetingProposals?: number | null;
  /** The handle of whoever made the thing the row is about. */
  from?: string | null;
  sourceId?: string | null;
  createdAt?: string | null;
  /** Who made the task the row is about, and for which person that maker works. */
  creatorKind?: string | null;
  creatorOwnerId?: string | null;
  /** The person the assignee works for (an agent's owner). */
  assigneeOwnerId?: string | null;
  /** The maker's person asks to approve every task first (autonomy "approval"). */
  creatorOwnerApproves?: boolean | null;
  /** The maker was removed (agent.delete): no agent follows up on it. */
  creatorDisabled?: boolean | null;
};

/** The fields of a request the role depends on (a request row has them). */
export type InboxRequestFacts = {
  question: { multiple?: boolean | null; withdrawal?: unknown };
  answeredAt: string | null;
  fallbackAt: string | null;
  stoppedAt: string | null;
  closedAt: string | null;
  deadline: string;
  targetId: string | null;
  ownerId: string;
  reviewerId: string | null;
  decision: string | null;
  approval: unknown;
  action: unknown;
  clarify: unknown;
  prompt: { interactive?: boolean | null } | null;
  handoff: {
    recoveredRunId?: string | null;
    capability?: string | null;
    ownerNotifiedAt?: string | null;
    form?: string | null;
  } | null;
  /** The lost run a recovery question is about. */
  recoveryRunId?: string | null;
};

/** Rows about a task (or an idea) that the task card draws. */
const taskKinds = new Set([
  "assigned",
  "answer",
  "draft",
  "approval",
  "expiry",
  "suggestion",
  "mention",
  "experiment_due",
  "idea_revisit",
  "idea_draft",
  "idea_suggestion",
]);

/** Time rows to read, not to decide: a returned week, reminders, budgets. */
const timeNotices = new Set([
  "time_rejected",
  "time_runaway",
  "time_budget",
  "time_reminder",
]);

/**
 * The fields a card key of more than one row is made of (`inboxCardKey`):
 * rows of one card share one of them. Every other key names the row itself.
 */
export const inboxCardFields = [
  "requestId",
  "meetingId",
  "portfolioSuggestionId",
  "memoryDigestId",
  "taskId",
  "commentId",
  "experimentId",
  "ideaId",
  "ideaCommentId",
] as const satisfies readonly (keyof InboxRowFacts)[];

/** The card a row belongs to. Rows with the same key are one card. */
export function inboxCardKey(row: InboxRowFacts) {
  if (row.reviewAreas) return `areas:${row.id}`;
  if (row.kind === "notice") return `notice:${row.id}`;
  if (row.kind === "memory_digest" && row.memoryDigestId)
    return `memory_digest:${row.memoryDigestId}`;
  if (row.kind === "agent_connected") return `agent_connected:${row.id}`;
  if (row.kind === "key_ended") return `key_ended:${row.id}`;
  if (row.kind === "doc_change") return `doc_change:${row.id}`;
  if (row.requestId) return `request:${row.requestId}`;
  // A meeting is one card however many proposals it carries.
  if (row.kind === "meeting" && row.meetingId)
    return `meeting:${row.meetingId}`;
  if (row.portfolioSuggestionId)
    return `portfolio:${row.portfolioSuggestionId}`;
  if (taskKinds.has(row.kind) && (row.task != null || row.idea != null)) {
    switch (row.kind) {
      case "suggestion":
      case "mention":
        return `${row.kind}:${row.commentId}`;
      case "experiment_due":
        return `experiment_due:${row.experimentId}`;
      case "idea_revisit":
      case "idea_draft":
        return `${row.kind}:${row.ideaId}`;
      case "idea_suggestion":
        return `idea_suggestion:${row.ideaCommentId}`;
      default:
        return `task:${row.taskId}`;
    }
  }
  if ((row.kind === "time_submitted" && row.week) || timeNotices.has(row.kind))
    return `time:${row.id}`;
  return `item:${row.id}`;
}

const minute = 60_000;

/**
 * A task an agent made for the person it works for (or another agent of that
 * person) goes onto their list without asking: the row says so, it does not
 * wait. Not for a task someone else made, and not for one handed back with a
 * comment. The row does not tell whether the agent created the task
 * confirmed or assigned it later: both are the agent putting work on its own
 * person's list on their word (the circle rule, ops/records.ts).
 */
function ownAgentAssignment(row: InboxRowFacts, viewerId: string) {
  return (
    row.kind === "assigned" &&
    !row.commentId &&
    row.creatorKind === "agent" &&
    !!row.creatorOwnerId &&
    (row.creatorOwnerId === viewerId ||
      row.creatorOwnerId === row.assigneeOwnerId)
  );
}

/**
 * A person took a lost hand-over's run over themselves ("Take over
 * yourself" on its recovery card): they are its target and its reviewer, and
 * it was decided once. request.answer, the sweep, Slack, the role and the
 * web card read this one test (the desktop mirrors it in `taken_over`).
 */
export function takenOver(
  request: Pick<
    InboxRequestFacts,
    "targetId" | "reviewerId" | "decision" | "handoff"
  >,
) {
  return (
    !!request.targetId &&
    request.reviewerId === request.targetId &&
    request.decision === "once" &&
    !!request.handoff?.recoveredRunId
  );
}

/**
 * A draft one of this person's own agents made waits for nobody: the agent
 * files what it wants to suggest, the person looks when they like. It is one
 * bundled line under Notiert, never in the pile or a count, so thirty drafts
 * from a meeting never hide what an agent is blocked on. Unless the person
 * set their agents' autonomy to "approval": then every draft is the approval.
 * A removed agent's draft has nobody left to follow it up: the person decides.
 */
function ownAgentDraft(row: InboxRowFacts, viewerId: string) {
  return (
    row.kind === "draft" &&
    row.creatorKind === "agent" &&
    row.creatorOwnerId === viewerId &&
    !row.creatorOwnerApproves &&
    !row.creatorDisabled
  );
}

export function requestRole(
  request: InboxRequestFacts | null | undefined,
  viewerId: string,
  now: Date,
): InboxRole {
  // Gone, withdrawn, stopped, closed or answered: nothing left to decide.
  if (
    !request ||
    request.question.withdrawal ||
    request.stoppedAt ||
    request.closedAt ||
    request.answeredAt
  )
    return "record";
  // A request asks only its recipient; the rest of its audience (the agent's
  // person, the sending owner of a hand-over) reads it and is asked nothing.
  if ((request.reviewerId ?? request.ownerId) !== viewerId) return "record";
  const expired = !!request.fallbackAt || Date.parse(request.deadline) <= +now;
  const tookOver = takenOver(request) && request.targetId === viewerId;
  if (request.approval) return expired ? "record" : "blocker";
  // A takeover past its deadline: the agent went on with its fallback.
  if (request.action) return expired ? "record" : "blocker";
  if (request.clarify) return "blocker";
  if (request.handoff && request.targetId && !tookOver)
    // A hand-over waits for the person who reviews it, until decided.
    return expired || request.decision ? "record" : "blocker";
  // Past its deadline, request.answer takes none of these: a credential
  // (its card offers only the private field), a delivery of a run the
  // person took over, a recovery of a lost run.
  if (
    expired &&
    (tookOver ||
      request.handoff?.form === "credential" ||
      request.recoveryRunId)
  )
    return "record";
  // Offered by its tag, it waits for an agent to claim it; the owner is asked
  // only once nobody did (escalated, `ownerNotifiedAt`).
  if (
    request.handoff?.capability &&
    !request.targetId &&
    !request.handoff.ownerNotifiedAt
  )
    return "record";
  if (request.question.multiple) return "blocker";
  // A terminal-only harness prompt can only be acknowledged here.
  if (request.prompt && (!request.prompt.interactive || expired))
    return "record";
  return "blocker";
}

/**
 * Whether a line of the daily wiki digest still asks for a click. "More",
 * already-dormant projects and hints (broken links, tasks that look alike, a
 * statement no source backs) need no answer, so they never make the digest
 * wait (web, desktop, push, Slack and prime count the same way).
 */
export function digestLineWaits(line: { kind: string; resolved?: boolean }) {
  return (
    !line.resolved &&
    line.kind !== "more" &&
    line.kind !== "task_duplicates" &&
    line.kind !== "fact_flag" &&
    line.kind !== "lint" &&
    line.kind !== "dormant_project"
  );
}

/**
 * The role of one row for the person it belongs to. `record` is records.ts'
 * answer for a draft (an agent's own note); `request` the row's request.
 */
export function inboxRowRole(
  row: InboxRowFacts & { record?: boolean; digestOpen?: boolean | null },
  request: InboxRequestFacts | null | undefined,
  viewerId: string,
  now: Date,
): InboxRole {
  if (row.action === "withdrawn") return "record";
  // A new or ended agent connection is told, not asked: it was approved
  // when the prompt was copied or the consent page was confirmed. So is a
  // key grant that ended: it lists what was fetched, nobody waits. So is an
  // agent's sourced wiki change: applied, with one step to take it back.
  if (
    row.reviewAreas ||
    row.kind === "notice" ||
    row.kind === "agent_connected" ||
    row.kind === "key_ended" ||
    row.kind === "doc_change"
  )
    return "record";
  // The daily wiki digest waits while a line still asks for a click (a
  // suggestion, a draft, a page to confirm, a project to wake); once all are
  // settled it is only a record of the day.
  if (row.kind === "memory_digest")
    return row.digestOpen ? "blocker" : "record";
  if (row.requestId) return requestRole(request, viewerId, now);
  // A meeting waits while Zack asks whether to read it or while proposals
  // are open for this person; a settled meeting is a record.
  if (row.kind === "meeting")
    return row.meetingState === "asking" || row.meetingProposals
      ? "blocker"
      : "record";
  if (row.portfolioSuggestionId) return "blocker";
  if (taskKinds.has(row.kind)) {
    if (row.task == null && row.idea == null) return "record";
    if (row.kind === "draft")
      return row.record || ownAgentDraft(row, viewerId) ? "record" : "blocker";
    return ownAgentAssignment(row, viewerId) ? "record" : "blocker";
  }
  if (row.kind === "time_submitted") return row.week ? "blocker" : "record";
  return "record";
}

/**
 * Drafts that one agent made for this person in one go are one card (a
 * "burst"): the same maker, the rows of one source, or a stream with no gap
 * longer than `burstGapMinutes` and no longer than `burstSpanHours` in all.
 * A source is one go by definition however long its drafts took; a stream
 * breaks into two cards when the agent pauses or keeps going for hours, so
 * unrelated work from different hours is never glued. A single draft stays an
 * ordinary card. Computed from what the rows carry (no stored batch), so
 * every counter that counts cards follows.
 */
export const burstGapMinutes = 20;
export const burstSpanHours = 2;

export const isBurstCard = (card: string) => card.startsWith("burst:");

/**
 * The rows with their `card` replaced for drafts that form a burst. Only
 * drafts that wait for the person (`role: "blocker"`) take part; an agent's
 * own notes stay what they are. The key of a source's burst is fixed by the
 * source; a stream's is anchored on its earliest draft.
 */
export function groupBursts<
  T extends InboxRowFacts & { card: string; role: InboxRole },
>(rows: readonly T[]): T[] {
  const parties = new Map<string, T[]>();
  for (const row of rows) {
    if (
      row.kind !== "draft" ||
      row.role !== "blocker" ||
      row.task == null ||
      !row.from ||
      !row.createdAt
    )
      continue;
    const key = `${row.from}\u0000${row.sourceId ?? ""}`;
    parties.set(key, [...(parties.get(key) ?? []), row]);
  }
  const keys = new Map<string, string>();
  for (const party of parties.values()) {
    const [first] = party;
    const from = first.from as string;
    if (first.sourceId) {
      if (party.length > 1)
        for (const row of party)
          keys.set(row.id, `burst:${from}:source:${first.sourceId}`);
      continue;
    }
    const sorted = [...party].sort(
      (a, b) =>
        Date.parse(a.createdAt as string) - Date.parse(b.createdAt as string) ||
        (a.id < b.id ? -1 : 1),
    );
    let run: T[] = [];
    const close = () => {
      if (run.length > 1)
        for (const row of run) keys.set(row.id, `burst:${from}:${run[0].id}`);
      run = [];
    };
    for (const row of sorted) {
      const at = Date.parse(row.createdAt as string);
      const last = run.at(-1);
      if (
        last &&
        (at - Date.parse(last.createdAt as string) > burstGapMinutes * minute ||
          at - Date.parse(run[0].createdAt as string) >
            burstSpanHours * 60 * minute)
      )
        close();
      run.push(row);
    }
    close();
  }
  return rows.map((row) =>
    keys.has(row.id) ? { ...row, card: keys.get(row.id) as string } : row,
  );
}

/**
 * One card per key, a blocker when any of its rows waits for the person, in
 * the order the rows came. `rows` carry `card` and their own `role`.
 */
export function inboxCards<T extends { card: string; role: InboxRole }>(
  rows: readonly T[],
) {
  const cards = new Map<string, { key: string; role: InboxRole; rows: T[] }>();
  for (const row of rows) {
    const card = cards.get(row.card);
    if (card) {
      card.rows.push(row);
      if (row.role === "blocker") card.role = "blocker";
    } else cards.set(row.card, { key: row.card, role: row.role, rows: [row] });
  }
  return [...cards.values()];
}

/** What the one order of the pile reads of a card (the apps' cards have it). */
export type CardOrder = {
  key: string;
  at: string;
  due?: string | null;
  /** An agent is stopped on it until the person acts. */
  waiting?: unknown;
  from?: { kind?: string | null } | null;
  draft?: boolean;
  type?: string;
};

/**
 * The one order of the pile. First what an agent is stopped on until this
 * person acts (a key request, an approval, a takeover, a credential, a
 * question: a card with `waiting`; only a terminal-only prompt is not), the
 * earliest deadline first. Then what people want before what agents want,
 * and a draft (one or a bundle) after everything an agent is blocked on;
 * inside each, the earlier deadline first, then the older arrival. Never by
 * any other kind: a kind is something the stack does not know. The server
 * slices `inbox.list` by it, the web draws by it.
 */
export function compareCards(a: CardOrder, b: CardOrder) {
  const waits = (card: CardOrder) => (card.waiting ? 0 : 1);
  if (waits(a) !== waits(b)) return waits(a) - waits(b);
  const from = (card: CardOrder) => (card.from?.kind === "agent" ? 1 : 0);
  if (from(a) !== from(b)) return from(a) - from(b);
  const proposal = (card: CardOrder) =>
    card.draft || card.type === "burst" ? 1 : 0;
  if (proposal(a) !== proposal(b)) return proposal(a) - proposal(b);
  if (a.due !== b.due) {
    if (!a.due) return 1;
    if (!b.due) return -1;
    return a.due < b.due ? -1 : 1;
  }
  if (a.at !== b.at) return a.at < b.at ? -1 : 1;
  return a.key < b.key ? -1 : a.key > b.key ? 1 : 0;
}

/** A card of `inbox.list` rows as the apps draw it, for `compareCards`. */
export function cardOrder(card: {
  key: string;
  role: InboxRole;
  rows: readonly (InboxRowFacts & {
    fromKind?: string | null;
    dueOn?: string | null;
    expiresAt?: string | null;
    experimentDueOn?: string | null;
    revisitOn?: string | null;
    requestDeadline?: string | null;
  })[];
}): CardOrder {
  const [lead] = card.rows;
  return {
    key: card.key,
    at: card.rows.reduce(
      (first, row) =>
        row.createdAt && row.createdAt < first ? row.createdAt : first,
      lead.createdAt ?? "",
    ),
    due: lead.requestId
      ? lead.requestDeadline
      : lead.kind === "expiry"
        ? lead.expiresAt?.slice(0, 10)
        : (lead.dueOn ?? lead.experimentDueOn ?? lead.revisitOn),
    waiting: !!lead.requestId && card.role === "blocker",
    from: { kind: lead.requestId ? "agent" : lead.fromKind },
    draft: card.rows.every(
      (row) => row.kind === "draft" || row.kind === "idea_draft",
    ),
    type: card.key.startsWith("burst:") ? "burst" : undefined,
  };
}

/** The cards that wait for the person: the pile, and every count of it. */
export function waitingCards<T extends { card: string; role: InboxRole }>(
  rows: readonly T[],
) {
  return inboxCards(rows).filter((card) => card.role === "blocker");
}

/**
 * How many cards wait for the person: those in these rows, plus the waiting
 * cards `inbox.list` left out past its `limit` (`waitingLeft`, on every row).
 */
export function waitingCount<
  T extends { card: string; role: InboxRole; waitingLeft?: number },
>(rows: readonly T[]) {
  return (
    waitingCards(rows).length +
    rows.reduce((left, row) => Math.max(left, row.waitingLeft ?? 0), 0)
  );
}
