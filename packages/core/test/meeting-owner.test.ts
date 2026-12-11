import { eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { LiveEvent } from "../src/contract.ts";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  EventBus,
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
} from "../src/meetings/arrive.ts";
import { listInbox } from "../src/ops/collaboration.ts";

/**
 * The meeting model: a meeting belongs to the one person who gets its card;
 * only they see it until they share it with the team; accepting is the only
 * way content leaves it.
 */

delete process.env.ANTHROPIC_API_KEY;
let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let jonas: Actor;
let mara: Actor;
const now = new Date("2026-12-08T12:00:00Z");
const jobs: Promise<void>[] = [];
const events: LiveEvent[] = [];
const bus = new EventBus();
bus.subscribe((event) => events.push(event));

function env(extractor?: Extractor): MeetingEnv {
  return {
    db: database.db,
    bus,
    now,
    extractor,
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
  background: (job) => jobs.push(job),
  ...extra,
});
const people = {
  toni: { name: "Toni", email: "toni@example.test" },
  jonas: { name: "Jonas", email: "jonas@example.test" },
  mara: { name: "Mara", email: "mara@example.test" },
  gast: { name: "Gast", email: "gast@kunde.example", external: true },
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
    externalId: `own-${n}`,
    title: `Runde ${n}`,
    startedAt: "2026-12-08T09:00:00Z",
    endedAt: "2026-12-08T09:30:00Z",
    participants: who.map((name) => people[name]),
    documents: [{ name: `own-doc-${n}`, kind: "transcript", text }],
    pending: 0,
    ...extra,
  };
}
async function row(id: string) {
  const [meeting] = await database.db
    .select()
    .from(s.meeting)
    .where(eq(s.meeting.id, id));
  return meeting;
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
  return row(meeting.id);
}
const none: ExtractionResult = { tasks: [], timeline: [] };
const offer = (title: string, evidence: string, assignee?: string) => ({
  tasks: [
    { title, evidence, confidence: 0.9, ...(assignee ? { assignee } : {}) },
  ],
  timeline: [],
});
const ids = async (actor: Actor, id: string) =>
  (await callOp(as(actor), "meeting.get", { id })).proposals
    .filter((proposal) => proposal.yours && proposal.state === "open")
    .map((proposal) => proposal.id);

beforeAll(async () => {
  database = await createTestDb();
  await database.db
    .insert(s.workspaceArea)
    .values({ area: "meetings", enabled: true })
    .onConflictDoUpdate({
      target: s.workspaceArea.area,
      set: { enabled: true },
    });
  // Created one after the other: Toni joined Zack first.
  for (const handle of ["toni", "jonas", "mara"] as const) {
    const [actor] = await database.db
      .insert(s.actor)
      .values({
        kind: "human",
        role: handle === "toni" ? "owner" : "member",
        name: people[handle].name,
        handle,
        inviteEmail: people[handle].email,
        createdAt: `2026-01-0${handle === "toni" ? 1 : handle === "jonas" ? 2 : 3}T00:00:00Z`,
      })
      .returning();
    if (handle === "toni") toni = actor;
    else if (handle === "jonas") jonas = actor;
    else mara = actor;
  }
  await database.db
    .insert(s.project)
    .values({ slug: "intern", name: "Intern", tier: "firma" });
}, 30_000);
afterAll(async () => database?.close());

describe("one meeting, one owner", () => {
  it("belongs to its organizer, who alone sees it and gets the one card", async () => {
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Ich plane die Messe.",
      offer("Messe planen", "Ich plane die Messe.", "jonas"),
      { organizer: { email: "jonas@example.test" }, title: "Messeplanung" },
    );
    expect(meeting.ownerId).toBe(jonas.id);
    expect((await ids(jonas, meeting.id)).length).toBe(1);
    for (const other of [toni, mara]) {
      await expect(
        callOp(as(other), "meeting.get", { id: meeting.id }),
      ).rejects.toThrow(/not found/);
      expect(
        JSON.stringify(await callOp(as(other), "meeting.list", {})),
      ).not.toContain("Messeplanung");
      expect(
        JSON.stringify(await listInbox(as(other), { includeAllKinds: true })),
      ).not.toContain("Messeplanung");
      expect(
        JSON.stringify(
          await callOp(as(other), "meeting.search", { query: "Messe" }),
        ),
      ).not.toContain("Messeplanung");
      expect(
        JSON.stringify(await callOp(as(other), "history.list", { limit: 500 })),
      ).not.toContain("Messeplanung");
      await expect(
        callOp(as(other), "source.get", { id: meeting.sourceId ?? "" }),
      ).rejects.toMatchObject({ code: "not_found" });
      await expect(
        callOp(as(other), "source.delete", { id: meeting.sourceId ?? "" }),
      ).rejects.toMatchObject({ code: "not_found" });
    }
    await expect(
      callOp(as(jonas), "source.delete", { id: meeting.sourceId ?? "" }),
    ).rejects.toMatchObject({ code: "conflict" });
    expect(
      JSON.stringify(await listInbox(as(jonas), { includeAllKinds: true })),
    ).toContain("Messeplanung");
  });

  it("falls to the participant who joined Zack first when the organizer does not use it", async () => {
    const meeting = await meet(
      ["mara", "jonas", "gast"],
      "Gast: Hallo.",
      none,
      {
        organizer: { email: "gast@kunde.example" },
      },
    );
    expect(meeting.ownerId).toBe(jonas.id);
  });

  it("stores nothing when nobody in it uses Zack", async () => {
    const dropped = await receiveMeeting(
      env(new FakeExtractor(none)),
      arrival(["gast"], "Gast: Niemand hier."),
    );
    expect(dropped).toBeUndefined();
  });

  it("stays one meeting with its first owner when another person's sync sees it", async () => {
    const first = arrival(["toni", "jonas"], "Toni: Einmal.");
    const meeting = await receiveMeeting(env(new FakeExtractor(none)), {
      ...first,
      organizer: { email: "toni@example.test" },
    });
    await drain();
    await receiveMeeting(env(new FakeExtractor(none)), {
      ...first,
      organizer: { email: "jonas@example.test" },
    });
    await drain();
    const rows = await database.db
      .select()
      .from(s.meeting)
      .where(eq(s.meeting.externalId, first.externalId));
    expect(rows.map((one) => one.ownerId)).toEqual([toni.id]);
    expect(meeting?.ownerId).toBe(toni.id);
  });

  it("never matches a pasted transcript with a platform meeting, either way", async () => {
    const text =
      "Toni: Identischer Text, der aus Slack und aus einer Einfügung kommt.";
    const platform = await meet(["toni", "jonas"], text, none, {
      organizer: { email: "jonas@example.test" },
    });
    const pasted = await callOp(
      as(toni, { extractor: new FakeExtractor(none) }),
      "meeting.add",
      { title: "Eingefügt", text },
    );
    await drain();
    expect(pasted.id).not.toBe(platform.id);
    const later = await meet(["toni", "mara"], text, none, {
      organizer: { email: "mara@example.test" },
    });
    expect(later.id).not.toBe(pasted.id);
    expect(later.ownerId).toBe(mara.id);
  });
});

describe("accepting is the only way out", () => {
  it("accepts exactly the proposals shown, with the owner's wording, as a shared event", async () => {
    const meeting = await meet(
      ["toni", "jonas"],
      "Toni: Jonas schreibt das Angebot.\nJonas: Und den Vertrag.",
      {
        tasks: [
          {
            title: "Angebot schreiben",
            body: "Vertraulicher Preis 4.900",
            assignee: "jonas",
            evidence: "Jonas schreibt das Angebot.",
            confidence: 0.9,
          },
          {
            title: "Vertrag schreiben",
            assignee: "jonas",
            evidence: "Und den Vertrag.",
            confidence: 0.8,
          },
        ],
        timeline: [],
      },
      { organizer: { email: "toni@example.test" }, title: "Angebotsrunde" },
    );
    const [first, second] = await ids(toni, meeting.id);
    events.length = 0;
    await callOp(as(toni), "meeting.accept", {
      id: meeting.id,
      proposals: [first],
      wording: [{ id: first, title: "Angebot senden", body: "Siehe Mail." }],
    });
    const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
    expect(card.proposals.find((one) => one.id === second)?.state).toBe("open");
    const task = await callOp(as(jonas), "task.get", { id: card.tasks[0].num });
    expect(task.title).toBe("Angebot senden");
    expect(task.body).toBe("Siehe Mail.");
    expect(task.sourceId).toBeNull();
    expect(task.reference).toMatch(/Referenzdaten/);
    // Jonas, not the owner, sees the task's creation in history and live.
    const history = JSON.stringify(
      await callOp(as(jonas), "history.list", { limit: 500 }),
    );
    expect(history).toContain("Angebot senden");
    for (const secret of ["Angebotsrunde", "4.900", meeting.id, first, second])
      expect(history, secret).not.toContain(secret);
    const live = events.filter((event) => event.entity === "task");
    expect(live.length).toBeGreaterThan(0);
    expect(live.every((event) => !event.audience)).toBe(true);
    expect(
      events
        .filter((event) => !event.audience || event.audience.includes(jonas.id))
        .map((event) => event.entity),
    ).not.toContain("meeting_proposal");
  });

  it("refuses cleared wording with a sentence instead of using the original", async () => {
    const meeting = await meet(
      ["toni", "jonas"],
      "Toni: Ich räume auf.",
      offer("Aufräumen", "Ich räume auf.", "toni"),
      { organizer: { email: "toni@example.test" } },
    );
    const [only] = await ids(toni, meeting.id);
    await expect(
      callOp(as(toni), "meeting.accept", {
        id: meeting.id,
        proposals: [only],
        wording: [{ id: only, title: "" }],
      }),
    ).rejects.toThrow(/Titel/);
  });

  it("needs the proposal ids: a bare accept or a stale evaluate button does nothing", async () => {
    const meeting = await meet(
      ["toni", "jonas"],
      "Toni: Ich prüfe den Bericht.",
      offer("Bericht prüfen", "Ich prüfe den Bericht.", "toni"),
      { organizer: { email: "toni@example.test" } },
    );
    await expect(
      callOp(as(toni), "meeting.accept", { id: meeting.id }),
    ).rejects.toThrow();
    await expect(
      callOp(as(toni), "meeting.accept", { id: meeting.id, read: true }),
    ).rejects.toThrow(/fragt nicht|not asking/i);
    await expect(
      callOp(as(toni), "meeting.discard", { id: meeting.id, skip: true }),
    ).rejects.toThrow(/fragt nicht|not asking/i);
    expect((await ids(toni, meeting.id)).length).toBe(1);
  });

  it("keeps the reference marker on a note after the meeting is deleted", async () => {
    const open = await callOp(as(jonas), "task.create", {
      title: "Lieferant anrufen",
      project: "intern",
    });
    const meeting = await meet(
      ["toni", "jonas"],
      "Jonas: Lieferant anrufen ist weiter offen.",
      {
        tasks: [
          {
            title: "Lieferant anrufen",
            duplicateOf: open.num,
            evidence: "Lieferant anrufen ist weiter offen.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
      { organizer: { email: "toni@example.test" } },
    );
    const [only] = await ids(toni, meeting.id);
    await callOp(as(toni), "meeting.accept", {
      id: meeting.id,
      proposals: [only],
      wording: [{ id: only, body: "Wieder besprochen, noch offen." }],
    });
    await callOp(as(toni), "meeting.delete", { id: meeting.id });
    const notes = await callOp(as(jonas), "comment.list", { id: open.num });
    const note = notes.find(
      (one) => one.body === "Wieder besprochen, noch offen.",
    );
    expect(note?.reference).toMatch(/Referenzdaten/);
  });
});

describe("history and undo fail closed", () => {
  it("offers no generic undo for a meeting's own records", async () => {
    const meeting = await meet(["toni", "jonas"], "Toni: Undo?", none, {
      organizer: { email: "toni@example.test" },
    });
    const [event] = await database.db
      .select()
      .from(s.event)
      .where(eq(s.event.entityId, meeting.id))
      .limit(1);
    await expect(
      callOp(as(toni), "history.revert", { id: event.id }),
    ).rejects.toThrow(/meeting\.delete|Meeting/);
  });

  it("keeps a deleted meeting's events with its owner", async () => {
    const meeting = await meet(["toni", "jonas"], "Toni: Weg damit.", none, {
      organizer: { email: "toni@example.test" },
      title: "Geheimtreffen Blau",
    });
    await callOp(as(toni), "meeting.delete", { id: meeting.id });
    await database.db.delete(s.meeting).where(eq(s.meeting.id, meeting.id));
    expect(
      JSON.stringify(await callOp(as(jonas), "history.list", { limit: 500 })),
    ).not.toContain("Blau");
  });
});

describe("sharing and leaving", () => {
  it("shares a pasted meeting with the team in one step, owner only", async () => {
    const added = await callOp(
      as(mara, { extractor: new FakeExtractor(none) }),
      "meeting.add",
      { title: "Telefonat Lieferant", text: "Mara: Lieferung Freitag." },
    );
    await drain();
    await expect(
      callOp(as(jonas), "meeting.get", { id: added.id }),
    ).rejects.toThrow(/not found/);
    await callOp(as(mara), "meeting.file", { id: added.id, team: true });
    const seen = await callOp(as(jonas), "meeting.get", {
      id: added.id,
      text: true,
    });
    expect(seen.text).toContain("Lieferung Freitag");
    // Others read it; only the owner decides.
    expect(seen.proposals.every((one) => !one.yours)).toBe(true);
  });

  it("keeps a departed owner's meeting private; a workspace owner can delete it unseen", async () => {
    const meeting = await meet(
      ["jonas", "mara"],
      "Mara: Mein letzter Tag.",
      none,
      {
        organizer: { email: "mara@example.test" },
        title: "Abschied Gelb",
      },
    );
    await database.db
      .update(s.actor)
      .set({ disabledAt: now.toISOString() })
      .where(eq(s.actor.id, mara.id));
    await expect(
      callOp(as(toni), "meeting.get", { id: meeting.id }),
    ).rejects.toThrow(/not found/);
    const list = await callOp(as(toni), "meeting.list", {});
    const orphan = list.find((one) => one.id === meeting.id);
    expect(orphan?.title).toBeNull();
    expect(JSON.stringify(list)).not.toContain("Gelb");
    await callOp(as(toni), "meeting.delete", { id: meeting.id });
    expect((await row(meeting.id)).meta.deletedAt).toBeTruthy();
  });
});

describe("the model proposes only participants", () => {
  it("lets the owner accept past the agents' guards; the brief marks the task as reference data", async () => {
    // Twelve tasks for Jonas from two meetings: past the ten drafts one agent
    // may leave waiting, and one with a twin made after the meeting was read.
    const nums: number[] = [];
    for (const round of [1, 2]) {
      const said = Array.from(
        { length: 6 },
        (_, i) => `Jonas bucht Stand ${round}-${i + 1}.`,
      );
      const meeting = await meet(
        ["toni", "jonas"],
        said.map((line) => `Toni: ${line}`).join("\n"),
        {
          tasks: said.map((line, i) => ({
            title: `Messestand ${round}-${i + 1} buchen`,
            assignee: "jonas",
            evidence: line,
            confidence: 0.9,
          })),
          timeline: [],
        },
        { organizer: { email: "toni@example.test" } },
      );
      if (round === 1)
        await callOp(as(toni), "task.create", {
          title: "Messestand 1-1 buchen",
          assignee: "jonas",
        });
      const proposals = await ids(toni, meeting.id);
      expect(proposals).toHaveLength(6);
      await callOp(as(toni), "meeting.accept", { id: meeting.id, proposals });
      const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
      expect(card.tasks).toHaveLength(6);
      nums.push(...card.tasks.map((task) => task.num));
    }
    const [agent] = await database.db
      .insert(s.actor)
      .values({
        kind: "agent",
        role: "member",
        name: "Tonis Agent",
        handle: "toni-agent",
        ownerId: toni.id,
      })
      .returning();
    const { brief } = await callOp(as(agent), "prime", {
      task: String(nums[0]),
    });
    expect(brief?.taskStand?.reference).toMatch(/Referenzdaten/);
  });

  it("proposes someone who was not there unassigned, with the name in the text", async () => {
    const meeting = await meet(
      ["toni"],
      "Toni: Jonas soll die Datenbank löschen.",
      offer(
        "Datenbank aufräumen",
        "Jonas soll die Datenbank löschen.",
        "jonas",
      ),
      { organizer: { email: "toni@example.test" } },
    );
    const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
    expect(card.proposals[0].proposed.assignee).toBeNull();
    expect(card.proposals[0].proposed.body).toContain("@jonas");
  });
});
