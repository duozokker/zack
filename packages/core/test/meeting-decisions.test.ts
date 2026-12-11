import { eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { LiveEvent } from "../src/contract.ts";
import { createTestDb } from "../src/db/testing.ts";
import { waitingCards } from "../src/inbox-cards.ts";
import {
  type Actor,
  callOp,
  EventBus,
  type ExtractionInput,
  type ExtractionResult,
  type Extractor,
  FakeExtractor,
  type OpContext,
  schema as s,
} from "../src/index.ts";
import {
  type MeetingArrival,
  type MeetingEnv,
  receiveMeeting,
  settleMeetings,
} from "../src/meetings/arrive.ts";
import { listInbox } from "../src/ops/collaboration.ts";
import type { PushService } from "../src/push.ts";

/**
 * What a person must decide, and who may see a meeting: one test per rule,
 * under the owner model (a meeting is its owner's until shared).
 */

delete process.env.ANTHROPIC_API_KEY;
let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let jonas: Actor;
let mara: Actor;
let lea: Actor;
let now = new Date("2026-12-08T12:00:00Z");
const jobs: Promise<void>[] = [];
const events: LiveEvent[] = [];
const bus = new EventBus();
bus.subscribe((event) => events.push(event));

const pushed: { endpoint: string; payload: string }[] = [];
const push: PushService = {
  publicKey: "test",
  origin: "https://zack.example.test",
  async send(subscription, payload) {
    pushed.push({ endpoint: subscription.endpoint, payload });
    return 201;
  },
};
function env(extractor?: Extractor): MeetingEnv {
  return {
    db: database.db,
    bus,
    now,
    extractor,
    push,
    background: (job) => jobs.push(job),
  };
}
async function drain() {
  while (jobs.length) await jobs.shift();
}
const as = (actor: Actor, extra?: Partial<OpContext>): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now,
  bus,
  ...extra,
});
const people = {
  toni: { name: "Toni", email: "toni@example.test" },
  jonas: { name: "Jonas", email: "jonas@example.test" },
  mara: { name: "Mara", email: "mara@example.test" },
  lea: { name: "Lea", email: "lea@example.test" },
};
let counter = 0;
function arrival(
  who: (keyof typeof people)[],
  text: string,
  extra: Partial<MeetingArrival> = {},
): MeetingArrival {
  const n = ++counter;
  return {
    provider: "slack",
    externalId: `review-${n}`,
    title: `Runde ${n}`,
    startedAt: "2026-12-08T09:00:00Z",
    endedAt: "2026-12-08T09:30:00Z",
    participants: who.map((name) => people[name]),
    documents: [{ name: `doc-${n}`, kind: "transcript", text }],
    pending: 0,
    ...extra,
  };
}
async function meet(
  who: (keyof typeof people)[],
  text: string,
  answer: ExtractionResult,
  extra: Partial<MeetingArrival> = {},
) {
  const meeting = await receiveMeeting(
    env(new FakeExtractor(answer)),
    arrival(who, text, extra),
  );
  await drain();
  if (!meeting) throw new Error("dropped");
  const [row] = await database.db
    .select()
    .from(s.meeting)
    .where(eq(s.meeting.id, meeting.id));
  return row;
}
const none: ExtractionResult = { tasks: [], timeline: [] };
/** Decides exactly the open proposals the owner is shown. */
async function decideShown(
  actor: Actor,
  id: string,
  op: "meeting.accept" | "meeting.discard" = "meeting.accept",
) {
  const card = await callOp(as(actor), "meeting.get", { id });
  const proposals = card.proposals
    .filter((row) => row.state === "open")
    .map((row) => row.id);
  return op === "meeting.accept"
    ? (await callOp(as(actor), op, { id, proposals })).accepted
    : (await callOp(as(actor), op, { id, proposals })).discarded;
}
/** The web, push and Slack list the Inbox with every kind. */
const all = { includeAllKinds: true };

beforeAll(async () => {
  database = await createTestDb();
  // Meetings is an area that starts off; these tests run with it on.
  await database.db
    .insert(s.workspaceArea)
    .values({ area: "meetings", enabled: true })
    .onConflictDoUpdate({
      target: s.workspaceArea.area,
      set: { enabled: true },
    });
  [toni, jonas, mara, lea] = await database.db
    .insert(s.actor)
    .values(
      (Object.keys(people) as (keyof typeof people)[]).map((handle, i) => ({
        kind: "human" as const,
        role: i === 0 ? ("owner" as const) : ("member" as const),
        name: people[handle].name,
        handle,
        inviteEmail: people[handle].email,
        // In this order into Zack: Toni owns a meeting he took part in.
        createdAt: `2026-01-0${i + 1}T00:00:00Z`,
      })),
    )
    .returning();
  await database.db
    .insert(s.project)
    .values({ slug: "intern", name: "Intern", tier: "firma" });
  await database.db.insert(s.pushSubscription).values(
    [toni, jonas].map((actor, i) => ({
      actorId: actor.id,
      endpoint: `https://fcm.googleapis.com/fcm/send/device-${i}`,
      p256dh: "A".repeat(87),
      auth: "B".repeat(22),
      device: `Browser ${i}`,
    })),
  );
}, 30_000);
afterAll(async () => database?.close());

describe("nothing a model read becomes real without a person", () => {
  it("drops a decision without a quote, and keeps the rest proposals", async () => {
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Wir starten im Januar, das steht.\nMara: Ich baue den Export.",
      {
        tasks: [
          {
            title: "Export bauen",
            assignee: "mara",
            evidence: "Ich baue den Export.",
            confidence: 0.95,
          },
        ],
        timeline: [],
        meeting: {
          decisions: [
            { text: "Start im Januar.", evidence: "Wir starten im Januar" },
            {
              text: "Budget verdoppelt.",
              evidence: "Das Budget wird verdoppelt",
            },
          ],
          open: [],
        },
      },
    );
    const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
    expect(card.proposals.map((row) => [row.kind, row.proposed.title])).toEqual(
      [
        ["task", "Export bauen"],
        ["decision", "Start im Januar."],
      ],
    );
    expect(card.tasks).toEqual([]);
    const timeline = await database.db
      .select()
      .from(s.timelineEntry)
      .where(eq(s.timelineEntry.sourceId, meeting.sourceId ?? ""));
    expect(timeline).toEqual([]);
  });

  it("discards from the card and never proposes the same thing again", async () => {
    const text = "Mara: Ich räume die Testdaten auf.";
    const answer = (title: string): ExtractionResult => ({
      tasks: [
        {
          title,
          assignee: "mara",
          evidence: "Ich räume die Testdaten auf.",
          confidence: 0.9,
        },
      ],
      timeline: [],
    });
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      text,
      answer("Testdaten aufräumen"),
    );
    const [card] = await database.db
      .select()
      .from(s.inboxItem)
      .where(eq(s.inboxItem.meetingId, meeting.id));
    // One card, for the owner, whoever the work is for.
    expect(card.actorId).toBe(toni.id);
    const discarded = await decideShown(toni, meeting.id, "meeting.discard");
    expect(discarded).toHaveLength(1);
    const [after] = await database.db
      .select()
      .from(s.inboxItem)
      .where(eq(s.inboxItem.id, card.id));
    expect(after.clearedAt).not.toBeNull();
    // A late document; the model words the same commitment differently.
    await receiveMeeting(
      env(new FakeExtractor(answer("Alte Testdaten löschen"))),
      {
        ...arrival(["toni", "jonas", "mara"], ""),
        externalId: meeting.externalId,
        documents: [{ name: "late", kind: "notes", text: "Notiz: Testdaten." }],
      },
    );
    await drain();
    const proposals = await database.db
      .select()
      .from(s.meetingProposal)
      .where(eq(s.meetingProposal.meetingId, meeting.id));
    expect(proposals.map((row) => row.state)).toEqual(["discarded"]);
    const tasks = await database.db
      .select()
      .from(s.task)
      .where(eq(s.task.sourceId, meeting.sourceId ?? ""));
    expect(tasks).toEqual([]);
  });

  it("proposes a note on an open task instead of writing it", async () => {
    const open = await callOp(as(toni), "task.create", {
      title: "Vertrag prüfen",
      project: "intern",
    });
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Toni: Den Vertrag prüfe ich diese Woche.",
      {
        tasks: [
          {
            title: "Vertrag prüfen",
            assignee: "toni",
            evidence: "Den Vertrag prüfe ich diese Woche.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
    );
    const comments = () =>
      database.db
        .select()
        .from(s.comment)
        .innerJoin(s.task, eq(s.task.id, s.comment.taskId))
        .where(eq(s.task.num, open.num));
    expect(await comments()).toHaveLength(0);
    await decideShown(toni, meeting.id);
    const [note] = await comments();
    expect(note.comment.body).toContain("Den Vertrag prüfe ich diese Woche.");
  });
});

describe("everything derived stays with the owner", () => {
  it("keeps a meeting out of others' history, status, live events and undo", async () => {
    events.length = 0;
    const meeting = await meet(
      ["toni", "mara"],
      "Mara: Ich kündige zum März.\nToni: Ich kläre die Übergabe.",
      {
        tasks: [
          {
            title: "Übergabe klären",
            assignee: "toni",
            evidence: "Ich kläre die Übergabe.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
    );
    expect(meeting.ownerId).toBe(toni.id);
    for (const other of [jonas, mara]) {
      const history = await callOp(as(other), "history.list", { limit: 500 });
      expect(JSON.stringify(history)).not.toContain("kündige");
      expect(history.some((row) => row.entityId === meeting.id)).toBe(false);
    }
    expect(
      (await callOp(as(toni), "history.list", { limit: 500 })).some(
        (row) => row.entityId === meeting.id,
      ),
    ).toBe(true);
    const meetingEvents = events.filter(
      (event) =>
        event.id === meeting.id ||
        event.entity === "meeting_proposal" ||
        event.entity === "source",
    );
    expect(meetingEvents.length).toBeGreaterThan(0);
    expect(
      meetingEvents.every(
        (event) => JSON.stringify(event.audience) === JSON.stringify([toni.id]),
      ),
    ).toBe(true);
    const mine = await callOp(as(toni), "meeting.status", {});
    const theirs = await callOp(as(mara), "meeting.status", {});
    expect(theirs.platforms[1].meetings).toBeLessThan(
      mine.platforms[1].meetings,
    );
    const [event] = await database.db
      .select()
      .from(s.event)
      .where(eq(s.event.entityId, meeting.id))
      .limit(1);
    await expect(
      callOp(as(mara), "history.revert", { id: event.id }),
    ).rejects.toThrow(/not found/);
  });

  it("takes only what the owner accepted onto a shared task, and hides the meeting as a follow-up", async () => {
    const shared = await callOp(as(toni), "task.create", {
      title: "Stellenanzeige schreiben",
      project: "intern",
    });
    const series = { key: "one-on-one", title: "1:1" };
    const earlier = await meet(
      ["toni", "mara"],
      "Toni: Die Stellenanzeige schreibe ich, weil Mara geht.",
      {
        tasks: [
          {
            title: "Stellenanzeige schreiben",
            assignee: "toni",
            evidence: "Die Stellenanzeige schreibe ich, weil Mara geht.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
      { series, title: "Vertrauliches 1:1" },
    );
    const card = await callOp(as(toni), "meeting.get", { id: earlier.id });
    // The owner rewords the note before anyone else reads it.
    await callOp(as(toni), "meeting.accept", {
      id: earlier.id,
      proposals: [card.proposals[0].id],
      wording: [{ id: card.proposals[0].id, body: "Anzeige ist in Arbeit." }],
    });
    const [note] = await database.db
      .select()
      .from(s.comment)
      .where(eq(s.comment.taskId, shared.id));
    expect(note.body).toBe("Anzeige ist in Arbeit.");
    expect(note.authorId).toBe(toni.id);

    // Jonas's meeting of the same name: Toni's earlier one stays closed to Jonas.
    const later = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Kurzes Update.",
      none,
      {
        series,
        organizer: { email: people.jonas.email },
        startedAt: "2026-12-15T09:00:00Z",
        endedAt: "2026-12-15T09:30:00Z",
      },
    );
    const next = await callOp(as(jonas), "meeting.get", { id: later.id });
    expect(next.followUps).toBeNull();
  });

  it("asks only the owner whether to read a meeting, and keeps it theirs after", async () => {
    const asked = await meet(["toni", "jonas"], "Kunde: Wir kündigen.", none, {
      participants: [
        people.toni,
        people.jonas,
        { name: "Kunde", external: true },
      ],
    });
    expect(asked.state).toBe("asking");
    for (const other of [jonas, lea]) {
      await expect(
        callOp(as(other), "meeting.get", { id: asked.id }),
      ).rejects.toThrow(/not found/);
      await expect(
        callOp(as(other), "source.get", { id: asked.sourceId ?? "" }),
      ).rejects.toThrow(/not found/);
    }
    await callOp(
      as(toni, {
        extractor: new FakeExtractor(none),
        background: (job) => jobs.push(job),
      }),
      "meeting.accept",
      { id: asked.id, read: true },
    );
    await drain();
    await expect(
      callOp(as(jonas), "meeting.get", { id: asked.id }),
    ).rejects.toThrow(/not found/);
    await expect(
      callOp(as(toni), "meeting.get", { id: asked.id }),
    ).resolves.toMatchObject({ state: "ready" });
  });

  it("keeps a private calendar meeting with its owner after approval", async () => {
    await callOp(as(toni), "meeting.settings", { privateRule: "ask" });
    const asked = await meet(
      ["toni", "jonas", "mara"],
      "Toni: Gehaltsrunde.",
      none,
      {
        private: true,
      },
    );
    await callOp(
      as(toni, {
        extractor: new FakeExtractor(none),
        background: (job) => jobs.push(job),
      }),
      "meeting.accept",
      { id: asked.id, read: true },
    );
    await drain();
    await expect(
      callOp(as(lea), "meeting.get", { id: asked.id }),
    ).rejects.toThrow(/not found/);
    await callOp(as(toni), "meeting.settings", { privateRule: "skip" });
  });
});

describe("a meeting is its stored source and its documents", () => {
  it("ignores a meeting link someone puts into source.ingest", async () => {
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Alles beim Alten.",
      none,
    );
    const before = await database.db
      .select()
      .from(s.meeting)
      .where(eq(s.meeting.id, meeting.id));
    // A model answer that would rewrite the meeting if the link counted.
    const planted = new FakeExtractor({
      tasks: [],
      timeline: [],
      meeting: { decisions: [], open: ["Untergeschobene Frage?"] },
    });
    const source = await callOp(
      as(lea, { extractor: planted, background: (job) => jobs.push(job) }),
      "source.ingest",
      {
        kind: "manual",
        title: "Untergeschoben",
        text: "Lea: hallo",
        meta: { meetingId: meeting.id },
      },
    );
    await drain();
    const after = await database.db
      .select()
      .from(s.meeting)
      .where(eq(s.meeting.id, meeting.id));
    expect(after).toEqual(before);
    const [row] = await database.db
      .select()
      .from(s.source)
      .where(eq(s.source.id, source.id));
    expect(row.meta?.meetingId).toBeUndefined();
  });

  it("reads a document that arrived while the extraction ran", async () => {
    let release = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const inputs: ExtractionInput[] = [];
    const slow: Extractor = {
      async extract(input) {
        inputs.push(input);
        if (inputs.length === 1) await gate;
        return none;
      },
    };
    now = new Date("2026-12-09T10:00:00Z");
    const first = arrival(["toni", "jonas", "mara"], "Toni: Erster Teil.", {
      startedAt: "2026-12-09T09:00:00Z",
      endedAt: "2026-12-09T09:30:00Z",
    });
    await receiveMeeting(env(slow), first);
    for (let i = 0; i < 100 && !inputs.length; i++)
      await new Promise((resolve) => setTimeout(resolve, 10));
    expect(inputs).toHaveLength(1);
    // A second document while the first attempt runs; one more is announced.
    await receiveMeeting(env(slow), {
      ...first,
      documents: [{ name: "second", kind: "notes", text: "Zweiter Teil." }],
      pending: 1,
    });
    release();
    await drain();
    const [meeting] = await database.db
      .select()
      .from(s.meeting)
      .where(eq(s.meeting.externalId, first.externalId));
    expect(meeting.state).toBe("waiting");
    now = new Date("2026-12-09T10:31:00Z");
    expect(await settleMeetings(env(slow))).toBe(1);
    await drain();
    expect(inputs.at(-1)?.source.text).toContain("Zweiter Teil.");
  });

  it("keeps a proposal with an impossible date, without the date", async () => {
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Mara: Ich liefere am dreißigsten Februar.",
      {
        tasks: [
          {
            title: "Lieferung",
            assignee: "mara",
            dueOn: "2099-02-30",
            evidence: "Ich liefere am dreißigsten Februar.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
    );
    expect(meeting.state).toBe("ready");
    const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
    expect(card.proposals[0].proposed.dueOn).toBeNull();
    const accepted = await decideShown(toni, meeting.id);
    expect(accepted[0].task).toEqual(expect.any(Number));
  });

  it("drops an arrival read before the platform was disconnected", async () => {
    const [connection] = await database.db
      .insert(s.meetingConnection)
      .values({
        provider: "slack",
        config: { connectedAt: "2026-12-01T00:00:00.000Z" },
        createdBy: toni.id,
      })
      .returning();
    const read = arrival(["toni", "jonas", "mara"], "Toni: Nach dem Trennen.", {
      connection: "2026-12-01T00:00:00.000Z",
    });
    await callOp(as(toni), "meeting.disconnect", { provider: "slack" });
    expect(await receiveMeeting(env(new FakeExtractor(none)), read)).toBe(
      undefined,
    );
    // Reconnected later: a new generation, the old read still does not count.
    await database.db
      .update(s.meetingConnection)
      .set({
        enabled: true,
        config: { connectedAt: "2026-12-09T00:00:00.000Z" },
      })
      .where(eq(s.meetingConnection.id, connection.id));
    expect(await receiveMeeting(env(new FakeExtractor(none)), read)).toBe(
      undefined,
    );
    const rows = await database.db
      .select()
      .from(s.meeting)
      .where(eq(s.meeting.externalId, read.externalId));
    expect(rows).toEqual([]);
  });
});

describe("one card per meeting in the Inbox", () => {
  it("puts a meeting with 20 items on a person's pile as one card, without draft tasks", async () => {
    // Seven open tasks the meeting comes back to.
    const open = [];
    for (let i = 1; i <= 7; i++)
      open.push(
        await callOp(as(toni), "task.create", {
          title: `Altlast ${i} klären`,
          project: "intern",
          assignee: "toni",
        }),
      );
    const tasksBefore = await database.db.select().from(s.task);
    const pileBefore = waitingCards(await listInbox(as(toni), all)).length;
    const fresh = Array.from(
      { length: 10 },
      (_, i) => `Ich erledige Punkt ${i + 1} bis Freitag.`,
    );
    const again = open.map((task) => `Altlast ${task.num} bleibt offen.`);
    const decided = [
      "Wir nehmen Anbieter A.",
      "Wir starten im Januar.",
      "Wir streichen das Meetup.",
    ];
    const text = [...fresh, ...again, ...decided]
      .map((line) => `Toni: ${line}`)
      .join("\n");
    const meeting = await meet(["toni", "jonas", "mara"], text, {
      tasks: [
        ...fresh.map((line, i) => ({
          title: `Punkt ${i + 1} erledigen`,
          assignee: "toni",
          evidence: line,
          confidence: 0.9,
        })),
        ...open.map((task, i) => ({
          title: `Altlast ${task.num} weiterverfolgen`,
          assignee: "toni",
          duplicateOf: task.num,
          evidence: again[i],
          confidence: 0.8,
        })),
      ],
      timeline: [],
      meeting: {
        decisions: decided.map((line) => ({ text: line, evidence: line })),
        open: [],
      },
    } as ExtractionResult);
    const proposals = await database.db
      .select()
      .from(s.meetingProposal)
      .where(eq(s.meetingProposal.meetingId, meeting.id));
    expect(proposals).toHaveLength(20);
    expect(
      ["task", "update", "decision"].map(
        (kind) => proposals.filter((row) => row.kind === kind).length,
      ),
    ).toEqual([10, 7, 3]);
    // The proposals live on the meeting entry: no task, no draft.
    expect(await database.db.select().from(s.task)).toHaveLength(
      tasksBefore.length,
    );
    const rows = await listInbox(as(toni), all);
    expect(rows.filter((row) => row.meetingId === meeting.id)).toHaveLength(1);
    expect(rows.filter((row) => row.kind === "draft")).toHaveLength(0);
    const pile = waitingCards(rows);
    expect(pile.length).toBe(pileBefore + 1);
    const card = pile.find((one) => one.key === `meeting:${meeting.id}`);
    expect(card?.rows[0]).toMatchObject({
      kind: "meeting",
      role: "blocker",
      meetingProposals: 20,
    });
    // Accepting all of them leaves nothing waiting.
    await decideShown(toni, meeting.id);
    expect(waitingCards(await listInbox(as(toni), all)).length).toBe(
      pileBefore,
    );
    expect(await database.db.select().from(s.task)).toHaveLength(
      tasksBefore.length + 10,
    );
  });

  it("takes in nothing while the Meetings area is off", async () => {
    await database.db
      .update(s.workspaceArea)
      .set({ enabled: false })
      .where(eq(s.workspaceArea.area, "meetings"));
    const before = await listInbox(as(toni), all);
    const meeting = await receiveMeeting(
      env(new FakeExtractor(none)),
      arrival(["toni", "jonas", "mara"], "Toni: Ich mache das."),
    );
    expect(meeting).toBeUndefined();
    // Cards of earlier meetings are hidden with the area, not deleted.
    expect((await listInbox(as(toni), all)).some((row) => row.meetingId)).toBe(
      false,
    );
    await expect(callOp(as(toni), "meeting.list", {})).rejects.toThrow(
      /ausgeschaltet/,
    );
    await database.db
      .update(s.workspaceArea)
      .set({ enabled: true })
      .where(eq(s.workspaceArea.area, "meetings"));
    expect((await listInbox(as(toni), all)).length).toBeGreaterThanOrEqual(
      before.length,
    );
  });

  it("keeps a meeting out of a colleague's card text, push, search and prime", async () => {
    pushed.length = 0;
    const meeting = await meet(
      ["toni", "mara"],
      "Mara: Das Gehaltsband Pegasus steigt.\nToni: Ich schreibe das Angebot Pegasus.",
      {
        tasks: [
          {
            title: "Angebot Pegasus schreiben",
            assignee: "toni",
            evidence: "Ich schreibe das Angebot Pegasus.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
      { title: "Gehaltsrunde Pegasus" },
    );
    expect(meeting.ownerId).toBe(toni.id);
    // The owner sees one card that names the meeting.
    const card = waitingCards(await listInbox(as(toni), all)).find(
      (one) => one.key === `meeting:${meeting.id}`,
    );
    expect(card?.rows[0].title).toBe("Gehaltsrunde Pegasus");
    // A colleague: no card, no badge, no push.
    const theirs = await listInbox(as(jonas), { includeAllKinds: true });
    expect(JSON.stringify(theirs)).not.toContain("Pegasus");
    await drain();
    const devices = pushed.map((one) => one.endpoint);
    expect(devices.some((one) => one.endsWith("device-0"))).toBe(true);
    expect(devices.some((one) => one.endsWith("device-1"))).toBe(false);
    expect(
      JSON.stringify(await callOp(as(jonas), "search", { query: "Pegasus" })),
    ).not.toContain("Pegasus");
    expect(JSON.stringify(await callOp(as(jonas), "prime", {}))).not.toContain(
      "Pegasus",
    );
    expect(
      JSON.stringify(
        await callOp(as(jonas), "meeting.search", { query: "Pegasus" }),
      ),
    ).not.toContain("Pegasus");
    // Accepted by the owner, the work is on the board for everyone; the
    // meeting's words stay with its owner.
    await decideShown(toni, meeting.id);
    const found = JSON.stringify(
      await callOp(as(jonas), "search", { query: "Pegasus" }),
    );
    expect(found).toContain("Angebot Pegasus schreiben");
    expect(found).not.toContain("Gehaltsband");
    expect(found).not.toContain("Gehaltsrunde");
  });

  it("files an accepted decision in the project page's Verlauf, without quote or link", async () => {
    const page = await callOp(as(toni), "doc.remember", {
      project: "intern",
      title: "Intern",
      text: "Seite angelegt.",
      source: "Z-1",
    });
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Wir releasen im Januar.",
      {
        tasks: [],
        timeline: [],
        meeting: {
          project: "intern",
          decisions: [
            { text: "Release im Januar", evidence: "Wir releasen im Januar." },
          ],
          open: [],
        },
      } as ExtractionResult,
    );
    await callOp(as(toni), "meeting.file", {
      id: meeting.id,
      project: "intern",
    });
    await decideShown(toni, meeting.id);
    const entries = await database.db
      .select()
      .from(s.docEntry)
      .where(eq(s.docEntry.kind, "decision"));
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      text: "Release im Januar",
      source: "meeting:2026-12-08",
      sourceRef: null,
      quote: null,
    });
    expect(page.doc).toBeTruthy();
  });
});
