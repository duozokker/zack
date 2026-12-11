import { randomBytes } from "node:crypto";
import {
  type Actor,
  callOp,
  EventBus,
  type OpContext,
  provisionActor,
  schema,
} from "@zack/core";
import {
  isBurstCard,
  waitingCards,
  waitingCount,
} from "@zack/core/inbox-cards";
import { createTestDb, enableTestAreas } from "@zack/core/testing";
import { and, eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { SlackConfig } from "./slack/config";
import { today, todayBlocks } from "./slack/notify";

/**
 * The number a person sees is the number of cards in their pile: the web
 * header, rail and badge, the push badge and Slack's digest all count the
 * same cards (packages/core/src/inbox-cards.ts).
 */

const now = new Date();
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let colleague: Actor;
let helper: Actor;
let theirAgent: Actor;
const send = vi.fn<NonNullable<OpContext["push"]>["send"]>();
const jobs: Promise<void>[] = [];
const context = (actor: Actor): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now,
  push: { publicKey: "test-key", origin: "https://zack.example.test", send },
  background: (job) => jobs.push(job),
});
const agent = async (handle: string, by: Actor) => {
  await callOp(context(by), "agent.create", { handle });
  const [row] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, handle));
  return row;
};
const config = { appUrl: "https://zack.example.test" } as SlackConfig;
// Slack lists at most eight cards; its heading always has the full count.
const slackLines = (cards: number) => Math.min(cards, 8);
const later = new Date(now.getTime() + 86_400_000).toISOString();
const question = (text: string) => ({
  activity: "Prüft die Exporte",
  blocker: "Ohne Entscheidung geht es nicht weiter",
  question: text,
  options: ["Ja", "Nein"],
  recommended: "Ja",
  reason: "Ja hält den Plan",
  fallback: "Ich nehme Ja",
});

beforeAll(async () => {
  // Key bundles keep a data key sealed under the server key.
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Owner", email: "owner@example.test" },
      { id: "colleague", name: "Colleague", email: "colleague@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  colleague = await provisionActor(database.db, second);
  // The first person's sign-up sets the default areas; switch all on after.
  await enableTestAreas(database.db);
  helper = await agent("helper", owner);
  theirAgent = await agent("their-agent", colleague);
  await callOp(context(owner), "project.create", {
    name: "Export",
    tier: "firma",
  });
}, 30_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await Promise.all(jobs.splice(0));
  await database?.close();
});

it("shows one number for the pile everywhere", async () => {
  const db = database.db;
  // 1. A draft from another person's agent: waits for the owner.
  await callOp(context(theirAgent), "task.create", {
    title: "Review the export mapping",
    assignee: owner.handle,
  });
  // 2. A task with answer options: an assigned and an answer row, one card.
  await callOp(context(colleague), "task.create", {
    title: "Pick the export format",
    assignee: owner.handle,
    options: ["CSV", "XLSX"],
  });
  // 3. A standalone question: no task, still waits for the owner.
  await callOp(context(helper), "request.ask", {
    ...question("Soll der Export nachts laufen?"),
    deadline: later,
  });
  // 4. A terminal-only harness prompt: can only be acknowledged here.
  const [prompt] = await db
    .insert(schema.request)
    .values({
      requesterId: helper.id,
      ownerId: owner.id,
      question: question("Sitzung wartet im Terminal"),
      deadline: later,
      prompt: {
        harness: "claude",
        machine: "laptop",
        cwd: "/work",
        session: "s-1",
        interactive: false,
      },
    })
    .returning();
  // 5. A returned hand-over: answered, nothing left to decide.
  const [returned] = await db
    .insert(schema.request)
    .values({
      requesterId: helper.id,
      ownerId: owner.id,
      question: question("Übergabe an den Builder"),
      deadline: later,
      answer: "Kein Zugriff auf das Repo",
      answeredAt: now.toISOString(),
      handoff: {
        capability: null,
        evidenceNeeded: "Link zum Commit",
        form: "text",
        returnedAt: now.toISOString(),
        returnedBy: [helper.id],
      },
    })
    .returning();
  // 8. A harvest: a draft an agent extracted from a source.
  const [source] = await db
    .insert(schema.source)
    .values({
      kind: "manual",
      title: "Notizen",
      text: "Export prüfen.",
      occurredAt: now.toISOString(),
      createdBy: helper.id,
      status: "ready",
    })
    .returning();
  const [harvested] = await db
    .insert(schema.task)
    .values({
      title: "Export prüfen",
      status: "draft",
      creatorId: helper.id,
      sourceId: source.id,
    })
    .returning();
  // 9. The daily wiki digest: one with a suggestion still to settle waits,
  // yesterday's with every line settled is a record, and one with only a
  // hint (tasks that look alike) asks nothing, so it is a record too.
  const digestLine = (resolved: boolean) => ({
    id: crypto.randomUUID(),
    kind: "doc_suggestion" as const,
    label: "Vorschlag zu Export-Handbuch",
    ref: "export-handbuch",
    actionId: crypto.randomUUID(),
    ...(resolved ? { resolved: true, resolution: "applied" } : {}),
  });
  const [openDigest, settledDigest, hintDigest] = await db
    .insert(schema.memoryDigest)
    .values([
      {
        actorId: owner.id,
        dayBerlin: "2026-06-02",
        lines: [digestLine(false), digestLine(true)],
        summaryText: "• Vorschlag zu Export-Handbuch",
      },
      {
        actorId: owner.id,
        dayBerlin: "2026-06-01",
        lines: [digestLine(true)],
        summaryText: "• Vorschlag zu Export-Handbuch",
      },
      {
        actorId: owner.id,
        dayBerlin: "2026-05-31",
        lines: [
          {
            id: "task_duplicates:1-2",
            kind: "task_duplicates" as const,
            label: "Sehen gleich aus: Z-1 und Z-2.",
            ref: "Z-1",
            actionId: "tasks:1-2",
          },
        ],
        summaryText: "• Sehen gleich aus",
      },
    ])
    .returning();
  // 10. A key request from the owner's own agent: waits for the owner.
  await callOp(context(owner), "key.create", {
    bundle: "export-keys",
    purpose: "Export tests",
    variables: ["EXPORT_KEY"],
  });
  const keyRequest = await callOp(context(helper), "key.request", {
    name: "EXPORT_KEY",
    reason: "Export testen",
    minutes: 10,
  });
  await db.insert(schema.inboxItem).values([
    // 11. A grant that ended after its values were fetched: a note to read.
    {
      actorId: owner.id,
      kind: "key_ended",
      title: "Zugriff von @helper auf EXPORT_KEY beendet",
      meta: { bundle: "export-keys", fetched: ["EXPORT_KEY"] },
    },
    {
      actorId: owner.id,
      kind: "memory_digest",
      memoryDigestId: openDigest.id,
      title: "Gedächtnis: 1 Punkt für dich",
    },
    {
      actorId: owner.id,
      kind: "memory_digest",
      memoryDigestId: settledDigest.id,
      title: "Gedächtnis: erledigt",
    },
    {
      actorId: owner.id,
      kind: "memory_digest",
      memoryDigestId: hintDigest.id,
      title: "Gedächtnis: 1 Hinweis",
    },
    { actorId: owner.id, kind: "request", requestId: prompt.id },
    { actorId: owner.id, kind: "request", requestId: returned.id },
    // 6. An informational notice from the background AI.
    {
      actorId: owner.id,
      kind: "notice",
      title: "Das KI-Budget ist zu 80 % verbraucht.",
    },
    // 7. A time-budget notice.
    {
      actorId: owner.id,
      kind: "time_budget",
      title: "Export: 90 % des Budgets",
    },
    { actorId: owner.id, kind: "draft", taskId: harvested.id },
    // 8. An agent this person connected: told, nothing to decide.
    {
      actorId: owner.id,
      kind: "agent_connected",
      title: "Claude Code ist verbunden",
    },
  ]);

  // The web: the rows the Inbox loads, counted as header, rail and badge count.
  const rows = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const pile = waitingCards(rows);
  // The draft from another person's agent, the task with answers, the
  // standalone question, the open digest and the key request wait; the rest
  // is Notiert, also the harvest this person's own agent made (ownAgentDraft).
  expect(pile).toHaveLength(5);
  const role = (match: (row: (typeof rows)[number]) => boolean) =>
    rows.find(match)?.role;
  expect(role((row) => row.requestId === prompt.id)).toBe("record");
  expect(role((row) => row.requestId === returned.id)).toBe("record");
  expect(role((row) => row.requestId === keyRequest.items[0].reviewId)).toBe(
    "blocker",
  );
  expect(role((row) => row.kind === "key_ended")).toBe("record");
  expect(role((row) => row.kind === "notice")).toBe("record");
  expect(role((row) => row.kind === "time_budget")).toBe("record");
  expect(role((row) => row.memoryDigestId === openDigest.id)).toBe("blocker");
  expect(role((row) => row.memoryDigestId === settledDigest.id)).toBe("record");
  expect(role((row) => row.memoryDigestId === hintDigest.id)).toBe("record");
  expect(role((row) => row.kind === "agent_connected")).toBe("record");
  expect(role((row) => row.taskId === harvested.id)).toBe("record");
  const answer = rows.filter((row) => row.title === "Pick the export format");
  expect(answer.map((row) => row.kind).sort()).toEqual(["answer", "assigned"]);
  expect(new Set(answer.map((row) => row.card)).size).toBe(1);

  // Push: the badge on the next notification.
  const device = await callOp(context(owner), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/owner",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "owner",
  });
  await Promise.all(jobs.splice(0));
  send.mockClear();
  await callOp(context(owner), "push.test", { id: device.id });
  await Promise.all(jobs.splice(0));
  const [, payload] = send.mock.calls[0];
  expect(JSON.parse(payload).notification.app_badge).toBe(String(pile.length));

  // Slack: the waiting section lists exactly the cards of the pile.
  const data = await today({ db, bus: new EventBus() }, owner);
  const [, waiting] = todayBlocks(config, data, "de");
  const text = (waiting as { text: { text: string } }).text.text;
  const [heading, ...lines] = text.split("\n");
  expect(heading).toBe(`*Wartet auf dich (${pile.length})*`);
  expect(lines).toHaveLength(slackLines(pile.length));
  for (const card of pile) {
    const [first] = card.rows;
    const ref =
      first.task != null
        ? `Z-${first.task}>`
        : first.requestId
          ? `r=${first.requestId}`
          : `|${first.title}>`;
    expect(lines.filter((line) => line.includes(ref))).toHaveLength(1);
  }
  expect(waitingCards(data.inbox)).toHaveLength(pile.length);
});

it("counts a burst of drafts as one card on every surface", async () => {
  const before = waitingCards(
    await callOp(context(owner), "inbox.list", { includeAllKinds: true }),
  );
  // An agent turns a meeting into ten drafts for the owner within moments,
  // as many as one agent may keep waiting for one person (draftLimit).
  const burster = await agent("burster", colleague);
  for (let n = 1; n <= 10; n++)
    await callOp(context(burster), "task.create", {
      title: `Aus dem Meeting ${n}`,
      assignee: owner.handle,
    });
  const rows = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const burst = rows.filter((row) => row.title?.startsWith("Aus dem Meeting"));
  expect(burst).toHaveLength(10);
  expect(new Set(burst.map((row) => row.card)).size).toBe(1);
  expect(isBurstCard(burst[0].card)).toBe(true);
  const pile = waitingCards(rows);
  // Ten rows, one card: the pile grows by exactly one.
  expect(pile).toHaveLength(before.length + 1);
  expect(pile.find((card) => card.key === burst[0].card)?.rows).toHaveLength(
    10,
  );

  const device = await callOp(context(owner), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/owner-burst",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "owner-burst",
  });
  await Promise.all(jobs.splice(0));
  send.mockClear();
  await callOp(context(owner), "push.test", { id: device.id });
  await Promise.all(jobs.splice(0));
  const [, payload] = send.mock.calls[0];
  expect(JSON.parse(payload).notification.app_badge).toBe(String(pile.length));

  const data = await today({ db: database.db, bus: new EventBus() }, owner);
  expect(waitingCards(data.inbox)).toHaveLength(pile.length);
  const [, waiting] = todayBlocks(config, data, "de");
  const [heading, ...lines] = (
    waiting as { text: { text: string } }
  ).text.text.split("\n");
  expect(heading).toBe(`*Wartet auf dich (${pile.length})*`);
  expect(lines).toHaveLength(slackLines(pile.length));
  expect(lines.filter((line) => line.includes("10 Entwürfe"))).toHaveLength(1);
});

it("keeps the wiki digest apart from a burst by the same agent on the same day", async () => {
  const { db } = database;
  // Each day's digest replaces the older digest cards, so start from none.
  await db
    .delete(schema.inboxItem)
    .where(
      and(
        eq(schema.inboxItem.actorId, owner.id),
        eq(schema.inboxItem.kind, "memory_digest"),
      ),
    );
  const before = waitingCards(
    await callOp(context(owner), "inbox.list", { includeAllKinds: true }),
  );
  // One agent turns a meeting into five task drafts for the owner and writes
  // a wiki page draft and a suggestion; the day's digest lists the two wiki
  // items as lines.
  const scribe = await agent("scribe", colleague);
  for (let n = 1; n <= 5; n++)
    await callOp(context(scribe), "task.create", {
      title: `Protokoll ${n}`,
      assignee: owner.handle,
    });
  const [digest] = await db
    .insert(schema.memoryDigest)
    .values({
      actorId: owner.id,
      dayBerlin: "2026-06-03",
      lines: [
        {
          id: "doc_draft:protokoll",
          kind: "doc_draft",
          label: "Entwurf „Protokoll“ von @scribe freigeben?",
          ref: "protokoll",
          actionId: "protokoll",
        },
        {
          id: "doc_suggestion:export-handbuch",
          kind: "doc_suggestion",
          label: "Neuer Stand für „Export-Handbuch“ von @scribe übernehmen?",
          ref: "export-handbuch",
          actionId: crypto.randomUUID(),
        },
      ],
      summaryText: "• Entwurf „Protokoll“\n• Neuer Stand für „Export-Handbuch“",
    })
    .returning();
  await db.insert(schema.inboxItem).values({
    actorId: owner.id,
    kind: "memory_digest",
    memoryDigestId: digest.id,
    title: "Gedächtnis: 2 Punkte für dich",
  });

  const rows = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const burst = rows.filter((row) => row.title?.startsWith("Protokoll"));
  expect(burst).toHaveLength(5);
  expect(new Set(burst.map((row) => row.card)).size).toBe(1);
  expect(isBurstCard(burst[0].card)).toBe(true);
  const digestRow = rows.find((row) => row.memoryDigestId === digest.id);
  expect(digestRow?.card).toBe(`memory_digest:${digest.id}`);
  expect(digestRow?.role).toBe("blocker");
  // Two cards: the burst with its five drafts and the digest with its two
  // wiki lines. Neither swallows the other, nothing is counted twice.
  const pile = waitingCards(rows);
  expect(pile).toHaveLength(before.length + 2);
  expect(pile.find((card) => card.key === burst[0].card)?.rows).toHaveLength(5);
  expect(
    pile
      .find((card) => card.key === digestRow?.card)
      ?.rows.map((row) => row.id),
  ).toEqual([digestRow?.id]);

  const data = await today({ db, bus: new EventBus() }, owner);
  expect(waitingCards(data.inbox)).toHaveLength(pile.length);
  const [, waiting] = todayBlocks(config, data, "de");
  const [heading, ...lines] = (
    waiting as { text: { text: string } }
  ).text.text.split("\n");
  expect(heading).toBe(`*Wartet auf dich (${pile.length})*`);
  expect(lines).toHaveLength(slackLines(pile.length));
  expect(lines.filter((line) => line.includes("5 Entwürfe"))).toHaveLength(1);
  expect(
    lines.filter((line) => line.includes("Gedächtnis: 2 Punkte")),
  ).toHaveLength(1);

  // Settling the digest's lines takes only the digest card off the pile.
  await db
    .update(schema.memoryDigest)
    .set({
      lines: digest.lines.map((line) => ({
        ...line,
        resolved: true,
        resolution: "applied",
      })),
    })
    .where(eq(schema.memoryDigest.id, digest.id));
  const settled = waitingCards(
    await callOp(context(owner), "inbox.list", { includeAllKinds: true }),
  );
  expect(settled).toHaveLength(before.length + 1);
  expect(settled.some((card) => card.key === burst[0].card)).toBe(true);
});

it("does not count what an agent put on its own person's list, on any surface", async () => {
  const before = waitingCards(
    await callOp(context(owner), "inbox.list", { includeAllKinds: true }),
  );
  // The owner's own agents put tasks on the owner's list: nothing waits.
  const second = await agent("second-helper", owner);
  await callOp(context(helper), "task.create", {
    title: "Eigene Notiz vom Helfer",
    assignee: owner.handle,
    confirmed: true,
  });
  await callOp(context(second), "task.create", {
    title: "Eigene Notiz zum Exportpfad",
    assignee: owner.handle,
    confirmed: true,
  });
  // A colleague and the colleague's agent give the owner work: that waits.
  await callOp(context(colleague), "task.create", {
    title: "Kollegin gibt Arbeit",
    assignee: owner.handle,
  });
  const stranger = await agent("stranger", colleague);
  await callOp(context(stranger), "task.create", {
    title: "Fremder Agent gibt Arbeit",
    assignee: owner.handle,
    confirmed: true,
  });

  const rows = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const roleOf = (title: string) =>
    rows.filter((row) => row.title === title).map((row) => row.role);
  expect(roleOf("Eigene Notiz vom Helfer")).not.toContain("blocker");
  expect(roleOf("Eigene Notiz zum Exportpfad")).not.toContain("blocker");
  expect(roleOf("Kollegin gibt Arbeit")).toContain("blocker");
  expect(roleOf("Fremder Agent gibt Arbeit")).toContain("blocker");
  expect(
    rows.filter((row) => row.title?.startsWith("Eigene Notiz")),
  ).not.toHaveLength(0);

  const pile = waitingCards(rows);
  expect(pile).toHaveLength(before.length + 2);

  const device = await callOp(context(owner), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/owner-own",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "owner-own",
  });
  await Promise.all(jobs.splice(0));
  send.mockClear();
  await callOp(context(owner), "push.test", { id: device.id });
  await Promise.all(jobs.splice(0));
  const [, payload] = send.mock.calls[0];
  expect(JSON.parse(payload).notification.app_badge).toBe(String(pile.length));

  const data = await today({ db: database.db, bus: new EventBus() }, owner);
  expect(waitingCards(data.inbox)).toHaveLength(pile.length);
  const [, waiting] = todayBlocks(config, data, "de");
  const [heading, ...lines] = (
    waiting as { text: { text: string } }
  ).text.text.split("\n");
  expect(heading).toBe(`*Wartet auf dich (${pile.length})*`);
  expect(lines).toHaveLength(slackLines(pile.length));
  expect(lines.join("\n")).not.toContain("Eigene Notiz");

  // The agent briefing counts the same cards, kind by kind.
  const brief = await callOp(context(owner), "prime", {});
  const counted = Object.values(
    (brief as { inbox: Record<string, number> }).inbox,
  ).reduce((sum, count) => sum + count, 0);
  expect(counted).toBe(pile.length);
});

it("counts a key request, an ended grant, a digest and a burst on the same day alike everywhere", async () => {
  const { db } = database;
  await callOp(context(owner), "language.set", {
    language: "de",
    workspace: true,
  });
  // Start from an empty pile, so every card of this day is a Slack line.
  await db
    .update(schema.inboxItem)
    .set({ clearedAt: now.toISOString() })
    .where(eq(schema.inboxItem.actorId, owner.id));
  const before = waitingCards(
    await callOp(context(owner), "inbox.list", { includeAllKinds: true }),
  );
  // A colleague's agent turns a meeting into four drafts for the owner.
  const writer = await agent("writer", colleague);
  for (let n = 1; n <= 4; n++)
    await callOp(context(writer), "task.create", {
      title: `Tagesrunde ${n}`,
      assignee: owner.handle,
    });
  // The day's wiki digest still has a line to settle.
  const [digest] = await db
    .insert(schema.memoryDigest)
    .values({
      actorId: owner.id,
      dayBerlin: "2026-06-04",
      lines: [
        {
          id: "doc_draft:tagesrunde",
          kind: "doc_draft",
          label: "Entwurf „Tagesrunde“ von @writer freigeben?",
          ref: "tagesrunde",
          actionId: "tagesrunde",
        },
      ],
      summaryText: "• Entwurf „Tagesrunde“",
    })
    .returning();
  await db.insert(schema.inboxItem).values({
    actorId: owner.id,
    kind: "memory_digest",
    memoryDigestId: digest.id,
    title: "Gedächtnis: 1 Punkt für dich",
  });
  // The owner's own agent uses a key until the grant runs out: the owner
  // gets the record of what was fetched. A second request still waits.
  await callOp(context(owner), "key.create", {
    bundle: "day-keys",
    purpose: "Same-day tests",
    variables: ["DAY_KEY", "DAY_SPARE"],
  });
  await callOp(context(owner), "key.set", {
    name: "DAY_KEY",
    credential: "demo-day-value",
  });
  const used = await callOp(context(helper), "key.request", {
    name: "DAY_KEY",
    reason: "Tagesrunde exportieren",
    minutes: 1,
  });
  const card = used.items[0].reviewId;
  if (!card) throw new Error("Missing card");
  await callOp(context(owner), "request.answer", { id: card, verdict: "yes" });
  await callOp(context(helper), "key.fetch", { names: ["DAY_KEY"] });
  await callOp(
    { ...context(owner), now: new Date(now.getTime() + 2 * 60_000) },
    "sweep",
    {},
  );
  const pending = await callOp(context(helper), "key.request", {
    name: "DAY_SPARE",
    reason: "Zweiter Export",
    minutes: 10,
  });
  const waitingCard = pending.items[0].reviewId;

  const rows = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const burst = rows.filter((row) => row.title?.startsWith("Tagesrunde"));
  expect(new Set(burst.map((row) => row.card)).size).toBe(1);
  expect(isBurstCard(burst[0].card)).toBe(true);
  // The owner is also the agent's person: one note, the owner's, which
  // says what to change at the provider.
  const ended = rows.filter((row) => row.kind === "key_ended");
  expect(ended).toHaveLength(1);
  expect(ended[0].title).toContain("auf DAY_KEY aus „day-keys“ beendet");
  expect(ended[0].card).toBe(`key_ended:${ended[0].id}`);
  expect(ended[0].role).toBe("record");
  expect(JSON.stringify(rows)).not.toContain("demo-day-value");
  // The answered card left the Inbox when it was answered.
  expect(rows.some((row) => row.requestId === card)).toBe(false);
  expect(rows.find((row) => row.requestId === waitingCard)?.role).toBe(
    "blocker",
  );
  // Three new cards wait: the burst, the digest and the key request. The
  // ended grant is Notiert.
  const pile = waitingCards(rows);
  expect(pile).toHaveLength(before.length + 3);

  const device = await callOp(context(owner), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/owner-day",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "owner-day",
  });
  await Promise.all(jobs.splice(0));
  send.mockClear();
  await callOp(context(owner), "push.test", { id: device.id });
  await Promise.all(jobs.splice(0));
  const [, payload] = send.mock.calls[0];
  expect(JSON.parse(payload).notification.app_badge).toBe(String(pile.length));

  const data = await today({ db, bus: new EventBus() }, owner);
  expect(waitingCards(data.inbox)).toHaveLength(pile.length);
  const [, waiting] = todayBlocks(config, data, "de");
  const [heading, ...lines] = (
    waiting as { text: { text: string } }
  ).text.text.split("\n");
  expect(heading).toBe(`*Wartet auf dich (${pile.length})*`);
  expect(lines).toHaveLength(slackLines(pile.length));
  expect(lines.filter((line) => line.includes("4 Entwürfe"))).toHaveLength(1);
  expect(
    lines.filter((line) => line.includes(`r=${waitingCard}`)),
  ).toHaveLength(1);
  expect(lines.join("\n")).not.toContain("beendet");

  const brief = await callOp(context(owner), "prime", {});
  const counted = Object.values(
    (brief as { inbox: Record<string, number> }).inbox,
  ).reduce((sum, count) => sum + count, 0);
  expect(counted).toBe(pile.length);
});

it("treats lint and dormant-project digest lines as Notiert and keeps 60 pre-existing drafts out of the pile", async () => {
  const { db } = database;
  // Clear prior inbox rows for a clean morning's mix.
  await db
    .delete(schema.inboxItem)
    .where(eq(schema.inboxItem.actorId, owner.id));
  const harvester = await agent("harvester", owner);
  const [meetingSource] = await db
    .insert(schema.source)
    .values({
      kind: "transcript",
      title: "Wochenrunde",
      text: "Wochenrunde Notizen",
      occurredAt: now.toISOString(),
      createdBy: owner.id,
      status: "ready",
    })
    .returning();
  // 57 pre-existing drafts from one agent's harvest + 3 from meeting import.
  const baseAt = now.getTime() - 30 * 60_000;
  for (let i = 1; i <= 57; i++) {
    const [task] = await db
      .insert(schema.task)
      .values({
        title: `Ernte-Entwurf ${i}`,
        status: "draft",
        creatorId: harvester.id,
        assigneeId: owner.id,
        updatedAt: new Date(baseAt + i * 10_000).toISOString(),
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: owner.id,
      kind: "draft",
      taskId: task.id,
      createdAt: new Date(baseAt + i * 10_000).toISOString(),
    });
  }
  for (let i = 1; i <= 3; i++) {
    const [task] = await db
      .insert(schema.task)
      .values({
        title: `Meeting-Import ${i}`,
        status: "draft",
        creatorId: owner.id,
        assigneeId: owner.id,
        sourceId: meetingSource.id,
        updatedAt: new Date(baseAt + i * 5_000).toISOString(),
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: owner.id,
      kind: "draft",
      taskId: task.id,
      createdAt: new Date(baseAt + i * 5_000).toISOString(),
    });
  }
  // 1 assignment + 1 mention from colleague.
  const assigned = await callOp(context(colleague), "task.create", {
    title: "Vertrag für Nordlicht gegenlesen",
    assignee: owner.handle,
  });
  await callOp(context(colleague), "comment.add", {
    id: assigned.num,
    text: `@${owner.handle} bitte schau dir Absatz 3 an.`,
  });
  // "Bereiche prüfen", a digest with only lint + dormant_project, and 3 auto-merge doc_change records.
  const [quietDigest] = await db
    .insert(schema.memoryDigest)
    .values({
      actorId: owner.id,
      dayBerlin: "2026-06-05",
      lines: [
        {
          id: "lint:broken:seite",
          kind: "lint",
          label: "2 Links zeigen ins Leere, z. B. in „seite“.",
          ref: "seite",
          actionId: "broken:seite",
        },
        {
          id: "dormant_project:export",
          kind: "dormant_project",
          label: "„Export“ ruht: 14 Tage ohne Aktivität.",
          ref: "export",
          actionId: "export",
        },
      ],
      summaryText: "• 2 Links zeigen ins Leere\n• „Export“ ruht",
    })
    .returning();
  await db.insert(schema.inboxItem).values([
    {
      actorId: owner.id,
      kind: "mention",
      title: "Bereiche prüfen",
      action: "review-areas",
    },
    {
      actorId: owner.id,
      kind: "memory_digest",
      memoryDigestId: quietDigest.id,
      title: "Gedächtnis: 2 Punkte für dich",
    },
    ...Array.from({ length: 3 }, (_, i) => ({
      actorId: owner.id,
      kind: "doc_change" as const,
      title: `@zack-ki hat „Wiki-Seite ${i + 1}“ geändert`,
      meta: {
        doc: `wiki-seite-${i + 1}`,
        agent: "zack-ki",
        source: `Zusammenführung mit „Wiki-Seite ${i + 1} (Kopie)“`,
        fields: ["standMd"],
      },
    })),
  ]);

  const rows = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const pile = waitingCards(rows);
  // The owner's own agent's 57 drafts wait for nobody (Notiert, one bundled
  // line in both apps); 1 burst of 3 import drafts + 1 assignment + 1 mention.
  expect(pile).toHaveLength(3);
  expect(
    pile.find((card) => card.rows.length === 3)?.key.startsWith("burst:"),
  ).toBe(true);
  expect(pile.at(-1)?.rows.every((row) => row.kind === "draft")).toBe(true);
  const harvested = rows.filter((row) =>
    row.title?.startsWith("Ernte-Entwurf"),
  );
  expect(harvested).toHaveLength(57);
  expect(harvested.every((row) => row.role === "record")).toBe(true);
  // Bereiche prüfen, the quiet digest (lint + dormant_project), and the 3 auto-merges are Notiert.
  const noted = rows.filter((row) => row.role === "record");
  expect(noted.some((row) => row.reviewAreas)).toBe(true);
  expect(noted.some((row) => row.memoryDigestId === quietDigest.id)).toBe(true);
  expect(noted.filter((row) => row.kind === "doc_change")).toHaveLength(3);
});

it("never truncates old waiting approvals behind non-waiting rows, bundles before limit, paginates with cursor/hasMore, and lists all kinds by default", async () => {
  const { db } = database;
  const oldAt = new Date("2026-05-01T08:00:00Z").toISOString();
  const midAt = new Date("2026-05-05T08:00:00Z").toISOString();
  const recentBase = Date.parse("2026-06-08T10:00:00Z");

  // 1. One old live approval request (created 5+ weeks ago).
  const futureDeadline = new Date(now.getTime() + 7 * 86_400_000).toISOString();
  const [approvalReq] = await db
    .insert(schema.request)
    .values({
      ownerId: owner.id,
      requesterId: helper.id,
      question: {
        question: "Release production deploy?",
        options: ["Approve", "Decline"],
        recommended: "Approve",
        reason: "Tests green",
        fallback: "Hold deploy",
        blocker: "Needs human approval",
        activity: "Waiting for release approval",
      },
      approval: {
        fingerprint: "s7-release-v4",
        payload: {
          kind: "send-external",
          target: "Production release v4",
          values: [{ name: "version", value: "v4" }],
        },
      },
      deadline: futureDeadline,
      createdAt: oldAt,
    })
    .returning();
  await db.insert(schema.inboxItem).values({
    actorId: owner.id,
    kind: "request",
    requestId: approvalReq.id,
    createdAt: oldAt,
  });

  // 2. A burst of 25 waiting drafts from one agent (must bundle into 1 card before `limit`).
  // Another person's agent: drafts of the owner's own agents wait for nobody.
  const burstAgent = await agent("s7-burst-agent", colleague);
  for (let i = 1; i <= 25; i++) {
    const [task] = await db
      .insert(schema.task)
      .values({
        title: `Review Draft ${i}`,
        status: "draft",
        creatorId: burstAgent.id,
        assigneeId: owner.id,
        updatedAt: new Date(recentBase - 60_000 + i * 1_000).toISOString(),
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: owner.id,
      kind: "draft",
      taskId: task.id,
      createdAt: new Date(recentBase - 60_000 + i * 1_000).toISOString(),
    });
  }

  // 3. 30 newer non-waiting rows (> limit=15): notices, terminal-only requests, settled meetings.
  for (let i = 1; i <= 20; i++) {
    await db.insert(schema.inboxItem).values({
      actorId: owner.id,
      kind: "notice",
      title: `Informational notice ${i}`,
      createdAt: new Date(recentBase + i * 1_000).toISOString(),
    });
  }
  for (let i = 1; i <= 5; i++) {
    const [terminalReq] = await db
      .insert(schema.request)
      .values({
        ownerId: owner.id,
        requesterId: helper.id,
        question: {
          question: `Terminal prompt ${i}`,
          options: ["OK"],
          recommended: "OK",
          reason: "CLI prompt",
          fallback: "Ignore",
          blocker: "Terminal only",
          activity: "Running CLI step",
        },
        prompt: {
          harness: "claude",
          machine: "box",
          cwd: "/repo",
          session: `s-${i}`,
          interactive: false,
        },
        deadline: futureDeadline,
        createdAt: new Date(recentBase + 30_000 + i * 1_000).toISOString(),
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: owner.id,
      kind: "request",
      requestId: terminalReq.id,
      createdAt: new Date(recentBase + 30_000 + i * 1_000).toISOString(),
    });
  }
  for (let i = 1; i <= 5; i++) {
    const [settledMeeting] = await db
      .insert(schema.meeting)
      .values({
        ownerId: owner.id,
        provider: "upload",
        externalId: `s7-meeting-${i}`,
        title: `Settled meeting ${i}`,
        startedAt: midAt,
        state: "ready",
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: owner.id,
      kind: "meeting",
      meetingId: settledMeeting.id,
      createdAt: new Date(recentBase + 40_000 + i * 1_000).toISOString(),
    });
  }

  // Page 1 with limit=15 (< 30 non-waiting rows!):
  // The old live approval AND the 25-draft burst (1 card) MUST both appear!
  const page1 = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
    limit: 15,
  });
  const waiting1 = waitingCards(page1);
  expect(
    waiting1.some((card) => card.key === `request:${approvalReq.id}`),
  ).toBe(true);
  expect(
    waiting1.some(
      (card) => card.key.startsWith("burst:") && card.rows.length === 25,
    ),
  ).toBe(true);
  expect(page1.at(-1)?.hasMore).toBe(true);

  // Overflow is retrievable via cursor with no duplicate cards across pages.
  const seen = new Set(page1.map((row) => row.card));
  let cursor = page1.at(-1)?.card;
  let more = page1.at(-1)?.hasMore;
  let pages = 1;
  while (more && cursor && pages < 10) {
    const nextPage = await callOp(context(owner), "inbox.list", {
      includeAllKinds: true,
      limit: 15,
      cursor,
    });
    expect(nextPage.length).toBeGreaterThan(0);
    for (const row of nextPage) {
      expect(seen.has(row.card)).toBe(false);
    }
    for (const row of nextPage) seen.add(row.card);
    cursor = nextPage.at(-1)?.card;
    more = nextPage.at(-1)?.hasMore;
    pages++;
  }
  expect(more).toBeUndefined();
  expect(seen.size).toBeGreaterThanOrEqual(32);

  // A plain call lists every kind (a list without its requests made agents
  // conclude nothing waited); only the exact call older desktop
  // builds make ({limit: 500}, a person's token, plain REST) stays narrow.
  const cliRows = await callOp(
    { ...context(owner), via: "cli" },
    "inbox.list",
    { limit: 15 },
  );
  const mcpRows = await callOp(
    { ...context(owner), via: "mcp" },
    "inbox.list",
    { limit: 15 },
  );
  const apiRows = await callOp(
    { ...context(owner), via: "api" },
    "inbox.list",
    { limit: 15, includeAllKinds: true },
  );
  expect(cliRows.some((row) => row.requestId === approvalReq.id)).toBe(true);
  expect(mcpRows.some((row) => row.requestId === approvalReq.id)).toBe(true);
  const oldDesktopRows = await callOp(
    { ...context(owner), via: "api" },
    "inbox.list",
    { limit: 500 },
  );
  const personApiRows = await callOp(
    { ...context(owner), via: "api" },
    "inbox.list",
    { limit: 15 },
  );
  expect(personApiRows.some((row) => row.requestId === approvalReq.id)).toBe(
    true,
  );
  // An agent over plain REST gets every kind.
  await db.insert(schema.inboxItem).values({
    actorId: theirAgent.id,
    kind: "notice",
    title: "Hinweis für den Agenten",
  });
  const agentRows = await callOp(
    { ...context(theirAgent), via: "api" },
    "inbox.list",
    {},
  );
  expect(agentRows.some((row) => row.kind === "notice")).toBe(true);
  const narrowRows = await callOp(
    { ...context(owner), via: "mcp" },
    "inbox.list",
    { limit: 15, includeAllKinds: false },
  );
  expect(apiRows.some((row) => row.requestId === approvalReq.id)).toBe(true);
  expect(oldDesktopRows.some((row) => row.kind === "request")).toBe(false);
  expect(narrowRows.some((row) => row.kind === "request")).toBe(false);
});

it("counts waiting cards past the limit, and reads a full sample of records on to the next card", async () => {
  const { db } = database;
  const [user] = await db
    .insert(schema.user)
    .values({ id: "pile", name: "Toni Hartwig", email: "pile@example.test" })
    .returning();
  const person = await provisionActor(db, user);
  const base = Date.parse("2026-06-10T08:00:00Z");
  const at = (minutes: number) =>
    new Date(base + minutes * 60_000).toISOString();
  // Three open questions: three waiting cards.
  for (let i = 1; i <= 3; i++) {
    const [request] = await db
      .insert(schema.request)
      .values({
        ownerId: person.id,
        requesterId: helper.id,
        question: question(`Frage ${i}`),
        deadline: later,
        createdAt: at(i),
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: person.id,
      kind: "request",
      requestId: request.id,
      createdAt: at(i),
    });
  }
  // A settled meeting on 50 rows (one record card), then an older notice.
  const [meeting] = await db
    .insert(schema.meeting)
    .values({
      ownerId: person.id,
      provider: "upload",
      externalId: "pile-meeting",
      title: "Abgeschlossenes Treffen",
      startedAt: at(0),
      state: "ready",
    })
    .returning();
  for (let i = 1; i <= 50; i++)
    await db.insert(schema.inboxItem).values({
      actorId: person.id,
      kind: "meeting",
      meetingId: meeting.id,
      createdAt: at(100 + i),
    });
  await db.insert(schema.inboxItem).values({
    actorId: person.id,
    kind: "notice",
    title: "Älterer Hinweis",
    createdAt: at(50),
  });
  const list = (input: { limit?: number; cursor?: string }) =>
    callOp(context(person), "inbox.list", { includeAllKinds: true, ...input });

  // Two of three waiting cards fit; every surface still counts three.
  const two = await list({ limit: 2 });
  expect(waitingCards(two)).toHaveLength(2);
  expect(waitingCount(two)).toBe(3);
  expect(two.at(-1)?.hasMore).toBe(true);
  // One row hidden while its write is in flight keeps the rest counted.
  expect(waitingCount(two.slice(1))).toBe(2);
  expect(waitingCount(await list({}))).toBe(3);

  // One slot for records: the first 40 rows are all the meeting's. The page
  // shows the whole meeting and knows the notice comes after it.
  const four = await list({ limit: 4 });
  expect(four.filter((row) => row.meetingId === meeting.id)).toHaveLength(50);
  expect(four.some((row) => row.kind === "notice")).toBe(false);
  expect(four.at(-1)?.hasMore).toBe(true);
  const rest = await list({ limit: 4, cursor: four.at(-1)?.card });
  expect(rest.map((row) => row.kind)).toEqual(["notice"]);

  // A takeover past its deadline (request.wait gave the agent its fallback)
  // waits for nobody, in the SQL that picks waiting rows and in the role.
  const [takeover] = await db
    .insert(schema.request)
    .values({
      ownerId: person.id,
      requesterId: helper.id,
      question: question("DNS-Eintrag setzen"),
      action: { where: "Domainanbieter, Bereich DNS" },
      deadline: at(4),
      fallbackAt: at(4),
      createdAt: at(4),
    })
    .returning();
  await db.insert(schema.inboxItem).values({
    actorId: person.id,
    kind: "request",
    requestId: takeover.id,
    createdAt: at(200),
  });
  const three = await list({ limit: 3 });
  expect(three.some((row) => row.waitingLeft)).toBe(false);
  const all = await list({});
  expect(all.find((row) => row.requestId === takeover.id)?.role).toBe("record");
  expect(waitingCount(all)).toBe(3);
});

it("settling the last waiting line of a mixed digest keeps unread hints and Wake in Notiert until dismissed", async () => {
  const { db } = database;
  const doc = await callOp(context(owner), "doc.create", {
    slug: "s8-mixed-digest-page",
    title: "Mixed Digest Page",
    standMd: "Initial text.",
  });
  const [sug] = await db
    .insert(schema.docSuggestion)
    .values({
      docId: doc.id,
      authorId: helper.id,
      recipientId: owner.id,
      standMd: "Updated text.",
      base: { standMd: doc.standMd },
      reason: "Clarify wording",
    })
    .returning();
  const [digest] = await db
    .insert(schema.memoryDigest)
    .values({
      actorId: owner.id,
      dayBerlin: "2026-06-09",
      lines: [
        {
          id: `doc_suggestion:${sug.id}`,
          kind: "doc_suggestion",
          label: "Mixed Digest Page: Clarify wording",
          ref: doc.slug,
          actionId: sug.id,
        },
        {
          id: "dormant_project:s8-proj",
          kind: "dormant_project",
          label: "„Kartenpflege“ ruht: 14 Tage ohne Aktivität.",
          ref: "s8-proj",
          actionId: "s8-proj",
        },
        {
          id: "lint:broken:s8",
          kind: "lint",
          label: "1 Link zeigt ins Leere.",
          ref: doc.slug,
          actionId: "broken:s8",
        },
      ],
      summaryText: "• Mixed Digest Page\n• Kartenpflege ruht\n• 1 Link",
    })
    .returning();
  const [item] = await db
    .insert(schema.inboxItem)
    .values({
      actorId: owner.id,
      kind: "memory_digest",
      memoryDigestId: digest.id,
      title: "Gedächtnis: 1 Punkt für dich",
    })
    .returning();

  // Before resolving the waiting line: digest is a waiting blocker.
  const before = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  expect(before.find((row) => row.memoryDigestId === digest.id)?.role).toBe(
    "blocker",
  );

  // Dismiss the only waiting line: inbox item must NOT be cleared because
  // dormant_project (Wake) and lint lines are still unread!
  await callOp(context(owner), "suggestion.dismiss", { id: sug.id });
  const after = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  const afterRow = after.find((row) => row.memoryDigestId === digest.id);
  expect(afterRow).toBeDefined();
  expect(afterRow?.role).toBe("record");
  expect(afterRow?.clearedAt).toBeNull();
  expect(
    afterRow?.digestLines?.some(
      (line) => line.kind === "dormant_project" && !line.resolved,
    ),
  ).toBe(true);
  // Explicit dismiss clears it.
  await callOp(context(owner), "inbox.clear", { id: item.id, action: "done" });
  const cleared = await callOp(context(owner), "inbox.list", {
    includeAllKinds: true,
  });
  expect(cleared.some((row) => row.memoryDigestId === digest.id)).toBe(false);
});

it("slices the pile in its one order and reads a page's cards whole, however their rows interleave", async () => {
  const { db } = database;
  const [user] = await db
    .insert(schema.user)
    .values({
      id: "slice",
      name: "Toni Hartwig",
      email: "slice@example.test",
    })
    .returning();
  const person = await provisionActor(db, user);
  const base = now.getTime() - 86_400_000;
  const at = (minutes: number) =>
    new Date(base + minutes * 60_000).toISOString();
  // Three open questions; the oldest one is due first (all still ahead).
  const due = [at(2 * 1440), at(4 * 1440), at(3 * 1440)];
  const asked: string[] = [];
  for (const [i, deadline] of due.entries()) {
    const [request] = await db
      .insert(schema.request)
      .values({
        ownerId: person.id,
        requesterId: helper.id,
        question: question(`Frage ${i}`),
        deadline,
        createdAt: at(i),
      })
      .returning();
    asked.push(request.id);
    await db.insert(schema.inboxItem).values({
      actorId: person.id,
      kind: "request",
      requestId: request.id,
      createdAt: at(i),
    });
  }
  const list = (input: { limit?: number; cursor?: string }) =>
    callOp(context(person), "inbox.list", { includeAllKinds: true, ...input });
  // Past the limit is the latest deadline, not the oldest arrival.
  const two = await list({ limit: 2 });
  expect(new Set(two.map((row) => row.requestId))).toEqual(
    new Set([asked[0], asked[2]]),
  );

  // A settled meeting's 50 rows between 50 notices, one minute apart.
  const [meeting] = await db
    .insert(schema.meeting)
    .values({
      ownerId: person.id,
      provider: "upload",
      externalId: "slice-meeting",
      title: "Abgeschlossenes Treffen",
      startedAt: at(0),
      state: "ready",
    })
    .returning();
  for (let i = 1; i <= 100; i++)
    await db.insert(schema.inboxItem).values({
      actorId: person.id,
      ...(i % 2
        ? { kind: "notice", title: `Hinweis ${i}` }
        : { kind: "meeting", meetingId: meeting.id }),
      createdAt: at(100 + i),
    });
  // One slot for records: the meeting, whole, and the next card after it.
  const four = await list({ limit: 4 });
  expect(four.filter((row) => row.meetingId === meeting.id)).toHaveLength(50);
  expect(four.at(-1)?.hasMore).toBe(true);
  const rest = await list({ limit: 4, cursor: four.at(-1)?.card });
  expect(rest.filter((row) => row.meetingId === meeting.id)).toHaveLength(0);
  expect(rest.some((row) => row.kind === "notice")).toBe(true);
});

it("shows a waiting card whole past 200 waiting cards, and badges the pile without reading a record", async () => {
  const { db } = database;
  const [user] = await db
    .insert(schema.user)
    .values({
      id: "whole",
      name: "Toni Hartwig",
      email: "whole@example.test",
    })
    .returning();
  const person = await provisionActor(db, user);
  const [own] = await db
    .insert(schema.actor)
    .values({
      kind: "agent",
      role: "member",
      name: "whole-agent",
      handle: "whole-agent",
      ownerId: person.id,
    })
    .returning();
  const at = (minutes: number) =>
    new Date(now.getTime() - 86_400_000 + minutes * 60_000).toISOString();
  // 201 tasks the helper put on the person's list: 201 waiting cards.
  const tasks = await db
    .insert(schema.task)
    .values(
      Array.from({ length: 201 }, (_, i) => ({
        title: `Aufgabe ${i}`,
        status: "todo" as const,
        creatorId: helper.id,
        assigneeId: person.id,
      })),
    )
    .returning();
  const waiting = await db
    .insert(schema.inboxItem)
    .values(
      tasks.map((task, i) => ({
        actorId: person.id,
        kind: "assigned" as const,
        taskId: task.id,
        createdAt: at(10 + i),
      })),
    )
    .returning();
  // The person's own agent put a task on their list (a note), and later
  // answered on it (waits): one card, due first, with an older note row.
  const [noted] = await db
    .insert(schema.task)
    .values({
      title: "Eigene Aufgabe",
      status: "todo",
      creatorId: own.id,
      assigneeId: person.id,
      dueOn: "2026-01-01",
    })
    .returning();
  const [note] = await db
    .insert(schema.inboxItem)
    .values({
      actorId: person.id,
      kind: "assigned",
      taskId: noted.id,
      createdAt: at(0),
    })
    .returning();
  const [asked] = await db
    .insert(schema.inboxItem)
    .values({
      actorId: person.id,
      kind: "answer",
      taskId: noted.id,
      createdAt: at(400),
    })
    .returning();
  const notices = await db
    .insert(schema.inboxItem)
    .values(
      Array.from({ length: 5 }, (_, i) => ({
        actorId: person.id,
        kind: "notice" as const,
        title: `Hinweis ${i}`,
        createdAt: at(500 + i),
      })),
    )
    .returning();

  // 202 waiting cards overflow the page of 200; the first card is whole.
  const page = await callOp(context(person), "inbox.list", {
    includeAllKinds: true,
  });
  expect(waitingCount(page)).toBe(202);
  const card = page.filter((row) => row.taskId === noted.id);
  expect(card.map((row) => row.id).sort()).toEqual([asked.id, note.id].sort());
  expect(card.every((row) => row.role === "blocker")).toBe(true);

  // The badge counts the same 202 cards and reads only waiting rows.
  const device = await callOp(context(person), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/whole",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "whole",
  });
  await Promise.all(jobs.splice(0));
  send.mockClear();
  const client = database.db.$client;
  const query = client.query.bind(client);
  const read = new Set<unknown>();
  client.query = (async (...args: Parameters<typeof query>) => {
    const result = await query(...args);
    for (const row of result.rows)
      for (const value of Array.isArray(row)
        ? row
        : Object.values(row as object))
        read.add(value);
    return result;
  }) as typeof query;
  try {
    await callOp(context(person), "push.test", { id: device.id });
    await Promise.all(jobs.splice(0));
  } finally {
    client.query = query;
  }
  const [, payload] = send.mock.calls[0];
  expect(JSON.parse(payload).notification.app_badge).toBe("202");
  expect([note, ...notices].filter((row) => read.has(row.id))).toEqual([]);
  expect([asked, ...waiting].every((row) => read.has(row.id))).toBe(true);
});
