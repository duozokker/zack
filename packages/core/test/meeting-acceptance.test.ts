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
  resumeSources,
  schema as s,
} from "../src/index.ts";
import {
  type MeetingArrival,
  type MeetingEnv,
  receiveMeeting,
  settleMeetings,
} from "../src/meetings/arrive.ts";

/**
 * What an acceptance really does, filing, revisions and the area switch,
 * under the owner model (meeting-owner.test.ts covers who sees what).
 */

delete process.env.ANTHROPIC_API_KEY;
let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let jonas: Actor;
let lea: Actor;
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
    externalId: `r2-${n}`,
    title: `Runde ${n}`,
    startedAt: "2026-12-08T09:00:00Z",
    endedAt: "2026-12-08T09:30:00Z",
    participants: who.map((name) => people[name]),
    documents: [{ name: `r2-doc-${n}`, kind: "transcript", text }],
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
  answer: ExtractionResult | undefined,
  extra: Partial<MeetingArrival> = {},
) {
  const meeting = await receiveMeeting(
    env(answer ? new FakeExtractor(answer) : undefined),
    arrival(who, text, extra),
  );
  await drain();
  if (!meeting) throw new Error("dropped");
  return row(meeting.id);
}
const none: ExtractionResult = { tasks: [], timeline: [] };
/** Accepts exactly the open proposals the owner is shown. */
async function acceptShown(actor: Actor, id: string) {
  const card = await callOp(as(actor), "meeting.get", { id });
  return callOp(as(actor), "meeting.accept", {
    id,
    proposals: card.proposals
      .filter((row) => row.state === "open")
      .map((row) => row.id),
  });
}
async function setArea(enabled: boolean) {
  await database.db
    .insert(s.workspaceArea)
    .values({ area: "meetings", enabled })
    .onConflictDoUpdate({ target: s.workspaceArea.area, set: { enabled } });
}

beforeAll(async () => {
  database = await createTestDb();
  await setArea(true);
  [toni, jonas, , lea] = await database.db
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
  await database.db.insert(s.project).values([
    { slug: "intern", name: "Intern", tier: "firma" },
    { slug: "kunde", name: "Kunde", tier: "firma" },
  ]);
  await callOp(as(toni), "language.set", { language: "de", workspace: true });
}, 30_000);
afterAll(async () => database?.close());

describe("health counts only the viewer's meetings", () => {
  it("computes health only from the meetings the viewer can see", async () => {
    await database.db.insert(s.meetingConnection).values({
      provider: "google",
      enabled: true,
      config: {
        connectedAt: "2026-12-01T00:00:00Z",
        admin: "toni@example.test",
      },
      createdBy: toni.id,
    });
    for (const n of [1, 2])
      await receiveMeeting(env(), {
        ...arrival(["toni", "mara"], ""),
        provider: "google",
        externalId: `empty-${n}`,
        documents: [],
      });
    const mine = await callOp(as(toni), "meeting.status", {});
    const theirs = await callOp(as(jonas), "meeting.status", {});
    expect(mine.platforms[0].problem).toMatch(/without transcript/);
    expect(theirs.platforms[0].problem ?? "").not.toMatch(/without transcript/);
    await database.db
      .delete(s.meetingConnection)
      .where(eq(s.meetingConnection.provider, "google"));
  });
});

describe("a deleted meeting leaves no title behind", () => {
  it("scrubs the title from the meeting's, the source's and the series' history", async () => {
    const meeting = await meet(
      ["toni", "mara"],
      "Mara: Wir schließen den Standort Nord, das ist entschieden.",
      {
        tasks: [],
        timeline: [],
        meeting: {
          decisions: [
            {
              text: "Standort Nord wird geschlossen.",
              evidence: "Wir schließen den Standort Nord",
            },
          ],
          open: [],
        },
      },
      {
        provider: "google",
        series: { key: "nord-code" },
        title: "Standorte Nord",
      },
    );
    await callOp(as(toni), "meeting.delete", { id: meeting.id });
    const history = await database.db.select().from(s.event);
    expect(JSON.stringify(history)).not.toContain("Standorte Nord");
    expect(
      JSON.stringify(await database.db.select().from(s.meetingSeries)),
    ).not.toContain("Nord");
  });
});

describe("an acceptance either happens or says why not", () => {
  it("refuses a note on a task that was trashed or closed, and keeps the proposal open", async () => {
    for (const status of ["trash", "done"] as const) {
      const target = await callOp(as(toni), "task.create", {
        title: `Ziel ${status}`,
        project: "intern",
      });
      const meeting = await meet(
        ["toni", "jonas", "mara"],
        `Jonas: Ziel ${status} ist weiter offen.`,
        {
          tasks: [
            {
              title: `Ziel ${status}`,
              duplicateOf: target.num,
              evidence: `Ziel ${status} ist weiter offen.`,
              confidence: 0.9,
            },
          ],
          timeline: [],
        },
      );
      await database.db
        .update(s.task)
        .set({ status })
        .where(eq(s.task.id, target.id));
      await expect(acceptShown(toni, meeting.id)).rejects.toThrow(/Z-\d+/);
      const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
      expect(card.proposals[0].state).toBe("open");
    }
  });
});

describe("filing decides where accepted tasks go", () => {
  it("sends tasks to the project the meeting is filed under at acceptance", async () => {
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Ich bereite die Messe vor.",
      {
        tasks: [
          {
            title: "Messe vorbereiten",
            assignee: "jonas",
            evidence: "Ich bereite die Messe vor.",
            confidence: 0.9,
          },
        ],
        timeline: [],
        meeting: { project: "intern", decisions: [], open: [] },
      },
    );
    expect((await row(meeting.id)).projectId).not.toBeNull();
    await callOp(as(toni), "meeting.file", {
      id: meeting.id,
      project: "kunde",
    });
    await acceptShown(toni, meeting.id);
    const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
    expect(card.tasks[0].project).toBe("kunde");
  });

  it("keeps an explicit 'no project' through a later extraction", async () => {
    const first = arrival(["toni", "jonas", "mara"], "Toni: Erster Teil.");
    const meeting = await receiveMeeting(env(new FakeExtractor(none)), first);
    await drain();
    await callOp(as(toni), "meeting.file", {
      id: meeting?.id ?? "",
      project: null,
    });
    await receiveMeeting(
      env(
        new FakeExtractor({
          tasks: [],
          timeline: [],
          meeting: { project: "intern", decisions: [], open: [] },
        }),
      ),
      {
        ...first,
        documents: [
          ...first.documents,
          { name: "late-notes", kind: "notes", text: "Notizen: zweiter Teil." },
        ],
      },
    );
    await drain();
    expect((await row(meeting?.id ?? "")).projectId).toBeNull();
  });
});

describe("documents are read again when they change", () => {
  it("reads a revised document under the same name", async () => {
    const extractor = new FakeExtractor(none);
    const first = arrival(["toni", "jonas", "mara"], "Toni: Fassung eins.");
    await receiveMeeting(env(extractor), first);
    await drain();
    await receiveMeeting(env(extractor), {
      ...first,
      documents: [{ ...first.documents[0], text: "Toni: Fassung zwei." }],
    });
    await drain();
    expect(extractor.inputs.at(-1)?.source.text).toContain("Fassung zwei");
  });

  it("never takes two meetings for one because their text is the same", async () => {
    const text = Array.from(
      { length: 6 },
      (_, i) => `Toni: Exakt derselbe Text aus zwei Quellen, Zeile ${i + 1}.`,
    ).join("\n");
    const slack = await meet(["toni", "jonas", "mara"], text, none);
    const again = await receiveMeeting(env(new FakeExtractor(none)), {
      ...arrival(["toni", "jonas", "mara"], text),
      provider: "google",
      externalId: "conferenceRecords/same",
    });
    expect(again?.id).not.toBe(slack.id);
  });
});

describe("the Meetings switch stops every meeting worker", () => {
  it("leaves an interrupted meeting resumable while the area is off", async () => {
    const extractor = new FakeExtractor(none);
    const meeting = await meet(["toni", "jonas", "mara"], "Toni: Pause.", none);
    await database.db
      .update(s.source)
      .set({
        status: "processing",
        meta: {
          meetingId: meeting.id,
          processingAttempt: "a1",
          processingStartedAt: "2026-12-08T09:00:00Z",
        },
      })
      .where(eq(s.source.id, meeting.sourceId ?? ""));
    await database.db
      .update(s.meeting)
      .set({ state: "processing" })
      .where(eq(s.meeting.id, meeting.id));
    await setArea(false);
    const calls = extractor.inputs.length;
    try {
      await resumeSources({ db: database.db, bus, extractor });
      await drain();
    } finally {
      await setArea(true);
    }
    expect(extractor.inputs.length).toBe(calls);
    expect((await row(meeting.id)).state).toBe("waiting");
    await settleMeetings(env(extractor));
    await drain();
    expect(extractor.inputs.length).toBe(calls + 1);
    expect((await row(meeting.id)).state).toBe("ready");
  });
});

describe("source operations follow the meeting's owner", () => {
  it("does not let anyone else retry a meeting they cannot see", async () => {
    const meeting = await meet(
      ["jonas", "mara"],
      "Jonas: Nur wir zwei.",
      undefined,
      {
        title: "Zweiergespräch Geheim",
      },
    );
    expect(meeting.state).toBe("agent");
    await expect(
      callOp(as(toni), "source.retry", { id: meeting.sourceId ?? "" }),
    ).rejects.toThrow(/not found|nicht gefunden/i);
  });
});

describe("a transcript cannot steer who gets the work", () => {
  it("proposes work for someone who did not take part unassigned, with the name in the text", async () => {
    const meeting = await meet(
      ["toni", "jonas", "mara"],
      "Jonas: Lea soll die Datenbank löschen.",
      {
        tasks: [
          {
            title: "Datenbank aufräumen",
            assignee: "lea",
            evidence: "Lea soll die Datenbank löschen.",
            confidence: 0.9,
          },
        ],
        timeline: [],
      },
    );
    const card = await callOp(as(toni), "meeting.get", { id: meeting.id });
    expect(card.proposals[0].proposed.assignee).toBeNull();
    expect(card.proposals[0].proposed.body).toContain("lea");
    await acceptShown(toni, meeting.id);
    const after = await callOp(as(toni), "meeting.get", { id: meeting.id });
    const brief = await callOp(as(toni), "prime", {
      task: after.tasks[0].num,
    });
    expect(JSON.stringify(brief)).toMatch(/Referenzdaten/);
    expect(lea.id).toBeTruthy();
  });
});

describe("the narrowed promise", () => {
  it("drops an unread meeting's text when it turns private, without new documents", async () => {
    const first = arrival(
      ["toni", "jonas"],
      "Toni: Wir reden über die Umstrukturierung.",
      {
        pending: 1,
      },
    );
    const meeting = await receiveMeeting(env(new FakeExtractor(none)), first);
    await drain();
    if (!meeting) throw new Error("dropped");
    expect((await row(meeting.id)).state).toBe("waiting");
    await receiveMeeting(env(new FakeExtractor(none)), {
      ...first,
      private: true,
    });
    await drain();
    expect(await row(meeting.id)).toMatchObject({
      state: "skipped",
      sourceId: null,
    });
  });

  it("keeps a series' writes in its owner's history", async () => {
    const meeting = await meet(
      ["jonas", "toni"],
      "Jonas: Kurz zur Messe.",
      none,
      {
        series: { key: "messe-reihe" },
        organizer: { email: "jonas@example.test" },
      },
    );
    await callOp(as(jonas), "meeting.file", {
      id: meeting.id,
      project: "kunde",
    });
    const series = await database.db
      .select()
      .from(s.event)
      .where(eq(s.event.entityId, meeting.seriesId ?? ""));
    // Created with the meeting, filed with it: both in jonas's history only.
    expect(series).toHaveLength(2);
    for (const event of series) expect(event.audience).toEqual([jonas.id]);
    const theirs = await callOp(as(toni), "history.list", {});
    expect(JSON.stringify(theirs)).not.toContain(meeting.seriesId);
    // An event another person cannot see is no cursor for them.
    const page = await callOp(as(toni), "history.list", {
      before: series[0].id,
    });
    expect(page).toEqual([]);
  });

  it("refiles unseen meetings with their project without naming them", async () => {
    await database.db
      .insert(s.project)
      .values({ slug: "geheim", name: "Geheim", tier: "firma" });
    const meeting = await meet(
      ["jonas", "toni"],
      "Jonas: Nur für mich.",
      none,
      {
        organizer: { email: "jonas@example.test" },
      },
    );
    await callOp(as(jonas), "meeting.file", {
      id: meeting.id,
      project: "geheim",
    });
    const preview = await callOp(as(toni), "project.delete", {
      slug: "geheim",
      content: "move",
      target: "intern",
      dryRun: true,
    });
    expect(JSON.stringify(preview)).not.toContain(meeting.id);
    expect(JSON.stringify(preview)).not.toMatch(/meeting/i);
    const done = await callOp(as(toni), "project.delete", {
      slug: "geheim",
      content: "move",
      target: "intern",
    });
    expect(JSON.stringify(done)).not.toContain(meeting.id);
    const [intern] = await database.db
      .select()
      .from(s.project)
      .where(eq(s.project.slug, "intern"));
    expect((await row(meeting.id)).projectId).toBe(intern.id);
  });

  it("lists a departed owner's meeting only unfiltered, with nothing but its id", async () => {
    const meeting = await meet(
      ["lea", "toni"],
      "Lea: Mein letzter Termin.",
      none,
      {
        organizer: { email: "lea@example.test" },
      },
    );
    expect((await row(meeting.id)).ownerId).toBe(lea.id);
    await database.db
      .update(s.actor)
      .set({ disabledAt: now.toISOString() })
      .where(eq(s.actor.id, lea.id));
    try {
      const all = await callOp(as(toni), "meeting.list", {});
      expect(all.find((item) => item.id === meeting.id)).toMatchObject({
        orphan: true,
        title: null,
        provider: null,
        startedAt: null,
        state: null,
      });
      const filtered = await callOp(as(toni), "meeting.list", {
        from: "2026-01-01",
      });
      expect(filtered.map((item) => item.id)).not.toContain(meeting.id);
    } finally {
      await database.db
        .update(s.actor)
        .set({ disabledAt: null })
        .where(eq(s.actor.id, lea.id));
    }
  });
});
