import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  GERMAN_STATES,
  holidaysForYear,
  invokeOpWithEvents,
  registerSignalProvider,
  schema,
} from "../src/index.ts";
import type { PushService } from "../src/push.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
let memberAgent: Actor;

const sentPushes: {
  actorId?: string;
  endpoint: string;
  payload: Record<string, unknown>;
}[] = [];
const fakePush: PushService = {
  publicKey: "test-pub",
  origin: "https://zack.example.test",
  async send(subscription, payload) {
    sentPushes.push({
      actorId: subscription.actorId,
      endpoint: subscription.endpoint,
      payload: JSON.parse(payload),
    });
    return 201;
  },
};

const ctx = (actor = owner, at = "2026-04-20T12:00:00Z") => ({
  db: database.db,
  actor,
  via: "api" as const,
  now: new Date(at),
  tz: "Europe/Berlin",
  push: fakePush,
});

beforeAll(async () => {
  database = await createTestDb();
  [owner, member] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", handle: "owner", name: "Owner" },
      { kind: "human", role: "member", handle: "member", name: "Member" },
    ])
    .returning();
  [memberAgent] = await database.db
    .insert(schema.actor)
    .values([
      {
        kind: "agent",
        ownerId: member.id,
        handle: "member-agent",
        name: "Member Agent",
      },
    ])
    .returning();
  await database.db.insert(schema.pushSubscription).values([
    {
      actorId: owner.id,
      endpoint: "https://fcm.googleapis.com/fcm/send/owner-device",
      p256dh: "A".repeat(87),
      auth: "B".repeat(22),
      device: "Owner Browser",
    },
    {
      actorId: member.id,
      endpoint: "https://fcm.googleapis.com/fcm/send/member-device",
      p256dh: "C".repeat(87),
      auth: "D".repeat(22),
      device: "Member Browser",
    },
  ]);
  await callOp(ctx(), "project.create", {
    slug: "alpha",
    name: "Alpha",
    tier: "beratung",
    hourlyRateCents: 10000,
    billable: true,
  });
  await callOp(ctx(), "project.create", {
    slug: "beta",
    name: "Beta",
    tier: "firma",
    billable: false,
  });
}, 30_000);

afterAll(async () => {
  await new Promise((r) => setTimeout(r, 100));
  await database?.close();
});

it("computes German public holidays accurately for all 16 federal states across 2026 and 2027", () => {
  expect(GERMAN_STATES).toHaveLength(16);

  // Known Easter-based dates for 2026 (Easter = 2026-04-05) and 2027 (Easter = 2027-03-28).
  const expectedByYear: Record<
    number,
    {
      karfreitag: string;
      ostersonntag: string;
      ostermontag: string;
      himmelfahrt: string;
      pfingstsonntag: string;
      pfingstmontag: string;
      fronleichnam: string;
      bussUndBettag: string;
    }
  > = {
    2026: {
      karfreitag: "2026-04-03",
      ostersonntag: "2026-04-05",
      ostermontag: "2026-04-06",
      himmelfahrt: "2026-05-14",
      pfingstsonntag: "2026-05-24",
      pfingstmontag: "2026-05-25",
      fronleichnam: "2026-06-04",
      bussUndBettag: "2026-11-18",
    },
    2027: {
      karfreitag: "2027-03-26",
      ostersonntag: "2027-03-28",
      ostermontag: "2027-03-29",
      himmelfahrt: "2027-05-06",
      pfingstsonntag: "2027-05-16",
      pfingstmontag: "2027-05-17",
      fronleichnam: "2027-05-27",
      bussUndBettag: "2027-11-17",
    },
  };

  for (const year of [2026, 2027]) {
    const exp = expectedByYear[year];
    for (const state of GERMAN_STATES) {
      const list = holidaysForYear(year, state);
      const dates = new Set(list.map((h) => h.date));
      // Nationwide holidays present in all 16 states.
      expect(dates.has(`${year}-01-01`), `${state} Neujahr`).toBe(true);
      expect(dates.has(exp.karfreitag), `${state} Karfreitag`).toBe(true);
      expect(dates.has(exp.ostermontag), `${state} Ostermontag`).toBe(true);
      expect(dates.has(`${year}-05-01`), `${state} Tag der Arbeit`).toBe(true);
      expect(dates.has(exp.himmelfahrt), `${state} Himmelfahrt`).toBe(true);
      expect(dates.has(exp.pfingstmontag), `${state} Pfingstmontag`).toBe(true);
      expect(dates.has(`${year}-10-03`), `${state} Einheit`).toBe(true);
      expect(dates.has(`${year}-12-25`), `${state} 1. Weihnachtstag`).toBe(
        true,
      );
      expect(dates.has(`${year}-12-26`), `${state} 2. Weihnachtstag`).toBe(
        true,
      );

      // State-specific checks.
      expect(dates.has(`${year}-01-06`)).toBe(
        ["BW", "BY", "ST"].includes(state),
      );
      expect(dates.has(`${year}-03-08`)).toBe(["BE", "MV"].includes(state));
      expect(dates.has(exp.ostersonntag)).toBe(state === "BB");
      expect(dates.has(exp.pfingstsonntag)).toBe(state === "BB");
      expect(dates.has(exp.fronleichnam)).toBe(
        ["BW", "BY", "HE", "NW", "RP", "SL"].includes(state),
      );
      expect(dates.has(`${year}-08-15`)).toBe(state === "SL");
      expect(dates.has(`${year}-09-20`)).toBe(state === "TH");
      expect(dates.has(`${year}-10-31`)).toBe(
        ["BB", "HB", "HH", "MV", "NI", "SN", "ST", "SH", "TH"].includes(state),
      );
      expect(dates.has(`${year}-11-01`)).toBe(
        ["BW", "BY", "NW", "RP", "SL"].includes(state),
      );
      expect(dates.has(exp.bussUndBettag)).toBe(state === "SN");
    }
  }
});

it("sends no-timer reminders only in working hours, skips nights/weekends/holidays/absences and respects daily cap", async () => {
  // Disable owner reminders so we isolate member behavior cleanly.
  await callOp(ctx(owner), "time.preferences_update", {
    reminderEnabled: false,
  });
  await callOp(ctx(member), "time.preferences_update", {
    reminderEnabled: true,
    workStart: "09:00",
    workEnd: "17:00",
    reminderAfterMinutes: 30,
    reminderMaxPerDay: 2,
    holidayState: "BY",
  });
  const task = await callOp(ctx(owner), "task.create", {
    title: "API-Endpunkt fertigstellen",
    project: "alpha",
    assignee: member.handle,
  });
  // Seed a prior day entry so the reminder knows member's last task.
  await callOp(ctx(member, "2026-06-03T16:00:00+02:00"), "time.add", {
    task: task.num,
    start: "2026-06-03T14:00:00+02:00",
    end: "2026-06-03T15:00:00+02:00",
    description: "API-Entwurf",
  });

  // 1. Night (07:30) -> no reminder.
  sentPushes.length = 0;
  await callOp(ctx(owner, "2026-06-02T07:30:00+02:00"), "sweep", {});
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);

  // 2. Weekend (Saturday 2026-06-06 11:00) -> no reminder.
  await callOp(ctx(owner, "2026-06-06T11:00:00+02:00"), "sweep", {});
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);

  // 3. Bavaria holiday (Fronleichnam 2026-06-04 11:00) -> no reminder for member (BY)!
  await callOp(ctx(owner, "2026-06-04T11:00:00+02:00"), "sweep", {});
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);

  // 4. Absence day (2026-06-05 vacation) -> no reminder.
  await callOp(ctx(member, "2026-06-01T10:00:00+02:00"), "time.absence_add", {
    kind: "vacation",
    from: "2026-06-05",
    to: "2026-06-05",
  });
  await callOp(ctx(owner, "2026-06-05T11:00:00+02:00"), "sweep", {});
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);

  // 5. Regular workday (Monday 2026-06-08):
  // At 09:20 (only 20m after 09:00) -> too early, no reminder.
  await callOp(ctx(owner, "2026-06-08T09:20:00+02:00"), "sweep", {});
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);

  // At 09:35 (35m after 09:00) -> 1st reminder (1 push + 1 inbox line with last task).
  await new Promise((r) => setTimeout(r, 30));
  sentPushes.length = 0;
  await callOp(ctx(owner, "2026-06-08T09:35:00+02:00"), "sweep", {});
  // Wait a tick for afterCommit push job.
  await new Promise((r) => setTimeout(r, 30));
  // A reminder is a push only, never an Inbox item.
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);
  const reminders = sentPushes.filter(
    (p) =>
      p.actorId === member.id &&
      (p.payload.notification as { tag?: string })?.tag ===
        `zack-time-reminder-${member.id}`,
  );
  expect(reminders).toHaveLength(1);
  expect(
    (reminders[0].payload.notification as { body?: string }).body,
  ).toContain("API-Endpunkt fertigstellen");

  // At 09:50 (only 15m after 1st reminder) -> no new reminder yet.
  sentPushes.length = 0;
  await callOp(ctx(owner, "2026-06-08T09:50:00+02:00"), "sweep", {});
  await new Promise((r) => setTimeout(r, 20));
  expect(sentPushes.filter((p) => p.actorId === member.id)).toHaveLength(0);

  // At 10:10 (35m after 1st reminder) -> 2nd reminder, again a push only.
  await callOp(ctx(owner, "2026-06-08T10:10:00+02:00"), "sweep", {});
  await new Promise((r) => setTimeout(r, 30));
  expect(sentPushes.filter((p) => p.actorId === member.id)).toHaveLength(1);

  // At 11:00 -> daily cap (2) reached, no 3rd reminder!
  sentPushes.length = 0;
  await callOp(ctx(owner, "2026-06-08T11:00:00+02:00"), "sweep", {});
  await new Promise((r) => setTimeout(r, 20));
  expect(sentPushes.filter((p) => p.actorId === member.id)).toHaveLength(0);

  // Nothing waits in the Inbox after starting a timer either.
  const started = await callOp(
    ctx(member, "2026-06-08T11:05:00+02:00"),
    "time.start",
    { task: task.num },
  );
  expect(
    (await callOp(ctx(member), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_reminder",
    ),
  ).toHaveLength(0);
  await callOp(ctx(member, "2026-06-08T11:30:00+02:00"), "time.stop", {
    id: started.entry.id,
  });
});

it("detects runaway timers past cut-off or long-run limit and resolves keep, cut and discard", async () => {
  await callOp(ctx(owner), "time.preferences_update", {
    cutoffTime: "20:00",
    longRunMinutes: 480,
  });

  // Start timer at 15:00 on 2026-06-09.
  const started = await callOp(
    ctx(owner, "2026-06-09T15:00:00+02:00"),
    "time.start",
    { project: "alpha", description: "Fokusblock" },
  );

  // Before cutoff (19:50) -> not runaway.
  const beforeStatus = await callOp(
    ctx(owner, "2026-06-09T19:50:00+02:00"),
    "time.status",
    {},
  );
  expect(beforeStatus.runaway).toBeNull();

  // Past cutoff (20:15) -> runaway detected in status AND sweep emits 1 inbox + 1 push.
  sentPushes.length = 0;
  const afterStatus = await callOp(
    ctx(owner, "2026-06-09T20:15:00+02:00"),
    "time.status",
    {},
  );
  expect(afterStatus.runaway).toMatchObject({
    reason: "cutoff",
    cutoffTime: "20:00",
  });
  await callOp(ctx(owner, "2026-06-09T20:15:00+02:00"), "sweep", {});
  await new Promise((r) => setTimeout(r, 30));
  expect(
    (await callOp(ctx(owner), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_runaway",
    ),
  ).toHaveLength(1);
  expect(sentPushes.filter((p) => p.actorId === owner.id)).toHaveLength(1);

  // Second sweep does not duplicate the runaway alert.
  sentPushes.length = 0;
  await callOp(ctx(owner, "2026-06-09T20:30:00+02:00"), "sweep", {});
  await new Promise((r) => setTimeout(r, 20));
  expect(sentPushes.filter((p) => p.actorId === owner.id)).toHaveLength(0);

  // Decision 1: KEEP -> stays running, clears inbox, stops re-alerting.
  await callOp(
    ctx(owner, "2026-06-09T20:35:00+02:00"),
    "time.resolve_runaway",
    {
      id: started.entry.id,
      decision: "keep",
    },
  );
  expect(
    (await callOp(ctx(owner), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_runaway",
    ),
  ).toHaveLength(0);
  const keptStatus = await callOp(
    ctx(owner, "2026-06-09T20:40:00+02:00"),
    "time.status",
    {},
  );
  expect(keptStatus.entry?.id).toBe(started.entry.id);
  expect(keptStatus.runaway).toBeNull();

  // Decision 2: CUT at 18:30 -> stops timer at 18:30 (undoable!).
  const cutRes = await invokeOpWithEvents(
    ctx(owner, "2026-06-09T20:45:00+02:00"),
    "time.resolve_runaway",
    {
      id: started.entry.id,
      decision: "cut",
      end: "2026-06-09T18:30:00+02:00",
    },
  );
  expect(cutRes.data).toMatchObject({
    decision: "cut",
    entry: { id: started.entry.id, seconds: 3.5 * 3600 },
  });

  // Decision 3: Long-run alert before cutoff (08:00 -> 16:30 = 8.5h >= 480m) + DISCARD.
  const longRun = await callOp(
    ctx(owner, "2026-06-10T08:00:00+02:00"),
    "time.start",
    { project: "alpha", description: "Vergessener Timer" },
  );
  const longStatus = await callOp(
    ctx(owner, "2026-06-10T16:30:00+02:00"),
    "time.status",
    {},
  );
  expect(longStatus.runaway).toMatchObject({
    reason: "long_run",
    longRunMinutes: 480,
  });
  // Audit still detects long_timer over 12h independently.
  const auditOver12 = await callOp(
    ctx(owner, "2026-06-10T20:30:00+02:00"),
    "time.audit",
    { from: "2026-06-10", to: "2026-06-10", actor: owner.handle },
  );
  expect(auditOver12.findings.some((f) => f.kind === "long_timer")).toBe(true);

  const discarded = await invokeOpWithEvents(
    ctx(owner, "2026-06-10T16:35:00+02:00"),
    "time.resolve_runaway",
    { id: longRun.entry.id, decision: "discard" },
  );
  expect(discarded.data).toMatchObject({
    decision: "discard",
    entry: null,
    discardedId: longRun.entry.id,
  });
  expect(
    (await callOp(ctx(owner, "2026-06-10T16:36:00+02:00"), "time.status", {}))
      .entry,
  ).toBeNull();

  // Intentional late start after cutoff (20:30) does NOT false-trigger at 21:00.
  const late = await callOp(
    ctx(owner, "2026-06-10T20:30:00+02:00"),
    "time.start",
    { project: "alpha", description: "Abend-Deploy" },
  );
  const lateStatus = await callOp(
    ctx(owner, "2026-06-10T21:00:00+02:00"),
    "time.status",
    {},
  );
  expect(lateStatus.runaway).toBeNull();
  await callOp(ctx(owner, "2026-06-10T21:15:00+02:00"), "time.stop", {
    id: late.entry.id,
  });
});

it("manages pinned favourites and recents and starts a timer from a favourite", async () => {
  const task = await callOp(ctx(owner), "task.create", {
    title: "Support-Triage",
    project: "alpha",
    assignee: owner.handle,
  });
  const fav = await callOp(ctx(owner), "time.favourite_save", {
    task: task.num,
    description: "Tägliche Triage",
    label: "Triage",
  });
  // Saving the exact same combo updates rather than duplicating.
  const favDup = await callOp(ctx(owner), "time.favourite_save", {
    task: task.num,
    description: "Tägliche Triage",
    label: "Triage (Standard)",
  });
  expect(favDup.id).toBe(fav.id);

  // Start a timer directly from the favourite UUID.
  const started = await callOp(
    ctx(owner, "2026-06-11T09:00:00+02:00"),
    "time.start",
    { favourite: fav.id },
  );
  expect(started.entry).toMatchObject({
    taskId: task.id,
    description: "Tägliche Triage",
    billable: true,
  });
  await callOp(ctx(owner, "2026-06-11T09:30:00+02:00"), "time.stop", {
    id: started.entry.id,
  });

  // Add a different non-pinned entry so it appears in recents.
  await callOp(ctx(owner, "2026-06-11T10:30:00+02:00"), "time.add", {
    project: "beta",
    start: "2026-06-11T09:30:00+02:00",
    end: "2026-06-11T10:15:00+02:00",
    description: "Interne Planung",
  });

  const list = await callOp(ctx(owner), "time.favourites", {});
  expect(list.favourites.some((f) => f.id === fav.id)).toBe(true);
  // Pinned combo must NOT be duplicated in recents.
  expect(list.recents.some((r) => r.description === "Tägliche Triage")).toBe(
    false,
  );
  expect(list.recents.some((r) => r.description === "Interne Planung")).toBe(
    true,
  );

  const del = await invokeOpWithEvents(ctx(owner), "time.favourite_delete", {
    id: fav.id,
  });
  expect(del.data).toMatchObject({ deleted: true });
  // Undoable via history.revert!
  await callOp(ctx(owner), "history.revert", { id: del.events?.[0] ?? "" });
  expect(
    (await callOp(ctx(owner), "time.favourites", {})).favourites.some(
      (f) => f.id === fav.id,
    ),
  ).toBe(true);
});

it("performs atomic bulk edit and bulk delete as one undoable step respecting all locks", async () => {
  const e1 = await callOp(
    ctx(member, "2026-05-04T12:00:00+02:00"),
    "time.add",
    {
      project: "alpha",
      start: "2026-05-04T09:00:00+02:00",
      end: "2026-05-04T10:00:00+02:00",
      description: "Eintrag 1",
      billable: true,
    },
  );
  const e2 = await callOp(
    ctx(member, "2026-05-04T12:00:00+02:00"),
    "time.add",
    {
      project: "alpha",
      start: "2026-05-04T10:00:00+02:00",
      end: "2026-05-04T11:00:00+02:00",
      description: "Eintrag 2",
      billable: true,
    },
  );

  // Bulk update both in one undoable step.
  const bulk = await invokeOpWithEvents(
    ctx(member, "2026-05-04T12:05:00+02:00"),
    "time.bulk_update",
    {
      ids: [e1.id, e2.id],
      project: "beta",
      billable: false,
      description: "Gemeinsam geändert",
    },
  );
  expect(bulk.events).toHaveLength(1);
  expect(bulk.data).toMatchObject({
    count: 2,
    entries: [
      expect.objectContaining({
        billable: false,
        description: "Gemeinsam geändert",
      }),
      expect.objectContaining({
        billable: false,
        description: "Gemeinsam geändert",
      }),
    ],
  });

  // One history.revert restores BOTH entries!
  await callOp(ctx(member, "2026-05-04T12:06:00+02:00"), "history.revert", {
    id: bulk.events?.[0] ?? "",
  });
  const restored = await callOp(
    ctx(member, "2026-05-04T12:06:00+02:00"),
    "time.list",
    {
      ids: [e1.id, e2.id],
    },
  );
  expect(restored.entries.find((e) => e.id === e1.id)?.description).toBe(
    "Eintrag 1",
  );
  expect(restored.entries.find((e) => e.id === e2.id)?.description).toBe(
    "Eintrag 2",
  );

  // Lock 1: Approved week blocks bulk update & bulk delete atomically.
  const e3 = await callOp(
    ctx(member, "2026-05-11T12:00:00+02:00"),
    "time.add",
    {
      project: "alpha",
      start: "2026-05-11T09:00:00+02:00",
      end: "2026-05-11T10:00:00+02:00",
      description: "Offene Woche",
    },
  );
  await callOp(ctx(member, "2026-05-11T12:00:00+02:00"), "time.submit", {
    week: "2026-05-04",
  });
  await callOp(ctx(owner, "2026-05-11T12:00:00+02:00"), "time.approve", {
    actor: member.handle,
    week: "2026-05-04",
  });
  await expect(
    callOp(ctx(member, "2026-05-11T12:05:00+02:00"), "time.bulk_update", {
      ids: [e3.id, e1.id],
      description: "Darf nicht klappen",
    }),
  ).rejects.toThrow("approved");
  // e3 must remain untouched (atomic)!
  expect(
    (await callOp(ctx(member), "time.list", { ids: [e3.id] })).entries[0]
      .description,
  ).toBe("Offene Woche");
  await expect(
    callOp(ctx(member, "2026-05-11T12:05:00+02:00"), "time.bulk_delete", {
      ids: [e3.id, e1.id],
    }),
  ).rejects.toThrow("Protected time");

  // Reopen week, now test Lock 2: Invoiced entry blocks bulk edit & bulk delete.
  await callOp(ctx(owner, "2026-05-11T12:10:00+02:00"), "time.reopen", {
    actor: member.handle,
    week: "2026-05-04",
  });
  const billed = await callOp(
    ctx(owner, "2026-05-11T12:10:00+02:00"),
    "time.invoice_draft",
    { ids: [e1.id] },
  );
  await callOp(ctx(owner, "2026-05-11T12:10:00+02:00"), "time.invoice", {
    ref: "INV-BULK-1",
    ids: [e1.id],
    revision: billed.revision,
  });
  await expect(
    callOp(ctx(owner, "2026-05-11T12:11:00+02:00"), "time.bulk_update", {
      ids: [e3.id, e1.id],
      billable: false,
    }),
  ).rejects.toThrow("INV-BULK-1");
  await expect(
    callOp(ctx(owner, "2026-05-11T12:11:00+02:00"), "time.bulk_delete", {
      ids: [e3.id, e1.id],
    }),
  ).rejects.toThrow("Protected time");
  await callOp(ctx(owner, "2026-05-11T12:12:00+02:00"), "time.uninvoice", {
    ref: "INV-BULK-1",
  });

  // Lock 3: lockedUntil blocks bulk edit & bulk delete.
  await callOp(
    ctx(owner, "2026-05-11T12:13:00+02:00"),
    "time.settings_update",
    {
      lockedUntil: "2026-05-04",
    },
  );
  await expect(
    callOp(ctx(owner, "2026-05-11T12:14:00+02:00"), "time.bulk_update", {
      ids: [e3.id, e1.id],
      description: "Gesperrt",
    }),
  ).rejects.toThrow("locked");
  await callOp(
    ctx(owner, "2026-05-11T12:15:00+02:00"),
    "time.settings_update",
    {
      lockedUntil: null,
    },
  );

  // Bulk delete preview (dryRun) + execute + undo in one step.
  const preview = await callOp(
    ctx(member, "2026-05-11T12:16:00+02:00"),
    "time.bulk_delete",
    {
      ids: [e1.id, e2.id],
      dryRun: true,
    },
  );
  expect(preview.dryRun).toBe(true);
  const deleted = await invokeOpWithEvents(
    ctx(member, "2026-05-11T12:16:00+02:00"),
    "time.bulk_delete",
    { ids: [e1.id, e2.id] },
  );
  expect(deleted.events).toHaveLength(1);
  expect(
    (await callOp(ctx(member), "time.list", { ids: [e1.id, e2.id] })).entries,
  ).toHaveLength(0);
  await callOp(ctx(member, "2026-05-11T12:17:00+02:00"), "history.revert", {
    id: deleted.events?.[0] ?? "",
  });
  expect(
    (await callOp(ctx(member), "time.list", { ids: [e1.id, e2.id] })).entries,
  ).toHaveLength(2);
});

it("deducts holidays and absences from missing-day/capacity audit and calculates working-time balance", async () => {
  // Workspace default state: BE. Override member to BY (has Fronleichnam 2026-06-04).
  await callOp(ctx(owner), "time.settings_update", { holidayState: "BE" });
  await callOp(ctx(member), "time.preferences_update", { holidayState: "BY" });

  // Week 2026-06-01 (Mon) .. 2026-06-05 (Fri):
  // - Mon 06-01: 8h worked (normal)
  // - Tue 06-02: sick day
  // - Wed 06-03: 4h worked + half-day vacation (should NOT trigger low_capacity!)
  // - Thu 06-04: Fronleichnam (BY public holiday, 0 target!)
  // - Fri 06-05: already has full-day vacation from earlier test
  await callOp(ctx(member, "2026-06-01T18:00:00+02:00"), "time.add", {
    project: "alpha",
    start: "2026-06-01T09:00:00+02:00",
    end: "2026-06-01T17:00:00+02:00",
    description: "Montagsarbeit",
  });
  await callOp(ctx(member, "2026-06-02T10:00:00+02:00"), "time.absence_add", {
    kind: "sick",
    from: "2026-06-02",
    to: "2026-06-02",
  });
  await callOp(ctx(member, "2026-06-03T10:00:00+02:00"), "time.absence_add", {
    kind: "vacation",
    from: "2026-06-03",
    to: "2026-06-03",
    halfDay: true,
    note: "Nachmittag frei",
  });
  // Add 3h more on 06-03 (earlier test added 1h, total 4h = 50% of 8h capacity).
  await callOp(ctx(member, "2026-06-03T13:00:00+02:00"), "time.add", {
    project: "alpha",
    start: "2026-06-03T09:00:00+02:00",
    end: "2026-06-03T12:00:00+02:00",
    description: "Vormittagsarbeit",
  });

  // Audit the whole week as of 2026-06-08: ZERO missing_day and ZERO low_capacity findings!
  const auditRes = await callOp(
    ctx(member, "2026-06-08T12:00:00+02:00"),
    "time.audit",
    { from: "2026-06-01", to: "2026-06-05", actor: member.handle },
  );
  expect(
    auditRes.findings.filter(
      (f) => f.kind === "missing_day" || f.kind === "low_capacity",
    ),
  ).toHaveLength(0);

  // Balance check: Mon 8h target + Wed 4h target = 12h target; tracked = 8h + 4h = 12h -> balance 0!
  const bal = await callOp(ctx(member), "time.balance", {
    from: "2026-06-01",
    to: "2026-06-05",
  });
  expect(bal.people).toHaveLength(1);
  expect(bal.people[0]).toMatchObject({
    handle: member.handle,
    state: "BY",
    holidayDays: 1,
    sickDays: 1,
    vacationDays: 1.5,
    workdays: 1.5,
    targetSeconds: 12 * 3600,
    trackedSeconds: 12 * 3600,
    balanceSeconds: 0,
  });

  // Member cannot view owner's absences or balance.
  await expect(
    callOp(ctx(member), "time.absence_list", { actor: owner.handle }),
  ).rejects.toThrow("owner");
  await expect(
    callOp(ctx(member), "time.balance", {
      from: "2026-06-01",
      to: "2026-06-05",
      actor: "*",
    }),
  ).rejects.toThrow("owner");
});

it("warns owner once at 75, 90 and 100 percent for hours and money budgets, including monthly resets", async () => {
  // Project with 10h monthly hours budget AND €1000 monthly money budget (100€/h rate).
  await callOp(ctx(owner), "project.create", {
    slug: "retainer",
    name: "Retainer Kunde",
    tier: "beratung",
    hourlyRateCents: 10000, // 100 EUR / h
    billable: true,
    budgetMinutes: 600, // 10h
    budgetCents: 100_000, // 1000 EUR
    budgetMonthly: true,
  });

  // Member cannot see budgetCents on project.get or time.budgets.
  const memberProj = await callOp(ctx(member), "project.get", {
    slug: "retainer",
  });
  expect(memberProj).not.toHaveProperty("budgetCents");
  const memberBudgets = await callOp(
    ctx(member, "2026-07-05T12:00:00+02:00"),
    "time.budgets",
    { project: "retainer" },
  );
  expect(memberBudgets.projects[0]).not.toHaveProperty("budgetCents");

  const budgetInbox = async () =>
    (await callOp(ctx(owner), "inbox.list", { includeAllKinds: true })).filter(
      (i) => i.kind === "time_budget" && i.meta?.projectSlug === "retainer",
    );

  // Log 7h (70%) -> no warning yet.
  await callOp(ctx(owner, "2026-07-02T17:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-07-02T09:00:00+02:00",
    end: "2026-07-02T16:00:00+02:00",
    description: "Sprint 1",
  });
  expect(await budgetInbox()).toHaveLength(0);

  // Log 1h -> 8h (80%) -> 75% warning fires ONCE (for hours + money).
  await callOp(ctx(owner, "2026-07-03T11:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-07-03T09:00:00+02:00",
    end: "2026-07-03T10:00:00+02:00",
    description: "Sprint 2",
  });
  const at75 = await budgetInbox();
  expect(at75.filter((i) => i.meta?.threshold === 75)).toHaveLength(2); // 1 hours + 1 money

  // Log 30m -> 8.5h (85%) -> NO duplicate 75% warning!
  await callOp(ctx(owner, "2026-07-03T12:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-07-03T10:00:00+02:00",
    end: "2026-07-03T10:30:00+02:00",
    description: "Sprint 2b",
  });
  expect(
    (await budgetInbox()).filter((i) => i.meta?.threshold === 75),
  ).toHaveLength(2);

  // Log 45m -> 9.25h (92.5%) -> 90% warning fires ONCE.
  await callOp(ctx(owner, "2026-07-04T12:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-07-04T09:00:00+02:00",
    end: "2026-07-04T09:45:00+02:00",
    description: "Sprint 3",
  });
  expect(
    (await budgetInbox()).filter((i) => i.meta?.threshold === 90),
  ).toHaveLength(2);

  // Log 1h -> 10.25h (102.5%) -> 100% warning fires ONCE.
  await callOp(ctx(owner, "2026-07-05T12:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-07-05T09:00:00+02:00",
    end: "2026-07-05T10:00:00+02:00",
    description: "Sprint 4",
  });
  expect(
    (await budgetInbox()).filter((i) => i.meta?.threshold === 100),
  ).toHaveLength(2);

  // Another hour in July -> still no duplicate alerts!
  await callOp(ctx(owner, "2026-07-06T12:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-07-06T09:00:00+02:00",
    end: "2026-07-06T10:00:00+02:00",
    description: "Sprint 5",
  });
  expect(await budgetInbox()).toHaveLength(6); // 3 thresholds * 2 units

  // Next month (August 2026): monthly budget resets to 0%!
  const augBefore = await callOp(
    ctx(owner, "2026-08-03T12:00:00+02:00"),
    "time.budgets",
    { project: "retainer" },
  );
  expect(augBefore.projects[0]).toMatchObject({
    period: "2026-08",
    usedSeconds: 0,
    usedCents: 0,
    status: "ok",
  });
  // Logging 8h in August triggers fresh 75% alert for 2026-08.
  await callOp(ctx(owner, "2026-08-03T18:00:00+02:00"), "time.add", {
    project: "retainer",
    start: "2026-08-03T09:00:00+02:00",
    end: "2026-08-03T17:00:00+02:00",
    description: "August Arbeit",
  });
  const augAlerts = (await budgetInbox()).filter(
    (i) => i.meta?.period === "2026-08",
  );
  expect(augAlerts).toHaveLength(2);
  expect(augAlerts[0].meta?.threshold).toBe(75);
});

it("proposes day entries from tasks, comments, supervised agent runs, meetings and custom providers without writing entries", async () => {
  const day = "2026-09-15";
  const countEntries = async () =>
    (
      await database.db
        .select({ id: schema.timeEntry.id })
        .from(schema.timeEntry)
        .where(eq(schema.timeEntry.actorId, member.id))
    ).length;

  // 1. Task moved (doing -> done) by member.
  const t1 = await callOp(ctx(member, `${day}T09:00:00+02:00`), "task.create", {
    title: "Abrechnungs-Bug beheben",
    project: "alpha",
    assignee: member.handle,
  });
  await callOp(ctx(member, `${day}T09:15:00+02:00`), "task.status", {
    id: t1.num,
    status: "doing",
  });
  await callOp(ctx(member, `${day}T10:30:00+02:00`), "task.status", {
    id: t1.num,
    status: "done",
  });

  // 2. Comment written by member on another task.
  const t2 = await callOp(ctx(owner, `${day}T11:00:00+02:00`), "task.create", {
    title: "Kunden-Feedback prüfen",
    project: "alpha",
    assignee: member.handle,
  });
  await callOp(ctx(member, `${day}T11:30:00+02:00`), "comment.add", {
    id: t2.num,
    text: "Mit dem Kunden geklärt, passt so.",
  });

  // 3. Supervised agent run (memberAgent owned by member; task created the day before).
  const t3 = await callOp(
    ctx(member, "2026-09-14T16:00:00+02:00"),
    "task.create",
    {
      title: "Kleine Doku-Korrektur",
      body: "Typo korrigieren.",
      project: "alpha",
      weight: "easy",
      assignee: memberAgent.handle,
    },
  );
  const run = await callOp(
    ctx(memberAgent, `${day}T13:05:00+02:00`),
    "run.start",
    {
      task: t3.num,
      project: "alpha",
      executor: "claude",
      runner: "test-runner",
    },
  );
  await callOp(ctx(memberAgent, `${day}T13:06:00+02:00`), "task.stand", {
    id: `Z-${t3.num}`,
    goal: "Tippfehler in der Doku",
    done: "Korrigiert",
    next: "Nichts",
    where: "Doku",
    open: "Nichts",
  });
  await callOp(ctx(memberAgent, `${day}T13:06:30+02:00`), "run.finish", {
    id: run.id,
    runner: "test-runner",
    outcome: "done",
    evidence: "Doku korrigiert.",
  });

  // 4. Meeting source with explicit start and end.
  await database.db.insert(schema.source).values({
    kind: "transcript",
    title: "Wöchentlicher Kunden-Sync",
    text: "Protokoll vom Sync.",
    occurredAt: `${day}T15:00:00+02:00`,
    projectId: t1.projectId,
    createdBy: member.id,
    status: "ready",
    meta: {
      startedAt: `${day}T15:00:00+02:00`,
      endedAt: `${day}T15:45:00+02:00`,
    },
  });

  // 5. Register an external test provider (demonstrating calendar/desktop extension point).
  registerSignalProvider({
    id: "test_calendar",
    async collect({ date }) {
      if (date !== day) return [];
      return [
        {
          fingerprint: `cal:standup:${date}`,
          sourceKind: "calendar",
          title: "Daily Standup",
          evidence: "Kalendereintrag",
          startedAt: `${date}T08:30:00+02:00`,
          endedAt: `${date}T08:45:00+02:00`,
          projectId: t1.projectId,
          taskId: null,
          description: "Daily Standup",
        },
      ];
    },
  });

  await callOp(ctx(owner, `${day}T18:00:00+02:00`), "language.set", {
    workspace: true,
    language: "de",
  });
  const beforeCount = await countEntries();
  const res = await callOp(
    ctx(member, `${day}T18:00:00+02:00`),
    "time.suggest_day",
    { date: day },
  );
  // Strictly read-only: NEVER writes any time_entry!
  expect(await countEntries()).toBe(beforeCount);

  const kinds = new Set(res.suggestions.map((s) => s.sourceKind));
  expect(kinds.has("task_event")).toBe(true);
  expect(kinds.has("comment")).toBe(true);
  expect(kinds.has("agent_run")).toBe(true);
  expect(kinds.has("meeting")).toBe(true);
  expect(kinds.has("calendar")).toBe(true);

  const at = ctx(member, `${day}T18:00:00+02:00`);
  const english = await callOp(at, "time.suggest_day", {
    date: day,
    language: "en",
  });
  const englishRun = english.suggestions.find(
    (s) => s.sourceKind === "agent_run",
  );
  const germanRun = res.suggestions.find((s) => s.sourceKind === "agent_run");
  expect(englishRun?.evidence).not.toBe(germanRun?.evidence);
  expect(englishRun?.description).toBe(
    "Review/Steuerung: Kleine Doku-Korrektur",
  );
  await callOp(ctx(owner, `${day}T18:00:00+02:00`), "language.set", {
    workspace: true,
    language: "en",
  });
  const englishWorkspace = await callOp(at, "time.suggest_day", {
    date: day,
    language: "de",
  });
  expect(
    englishWorkspace.suggestions.find((s) => s.sourceKind === "agent_run")
      ?.description,
  ).toBe("Review and guidance: Kleine Doku-Korrektur");
  await callOp(ctx(owner, `${day}T18:00:00+02:00`), "language.set", {
    workspace: true,
    language: "de",
  });
  const meeting = res.suggestions.find((s) => s.sourceKind === "meeting");
  expect(meeting).toBeDefined();
  if (!meeting) return;
  expect(meeting.seconds).toBe(45 * 60);
  expect(meeting.description).toBe("Wöchentlicher Kunden-Sync");

  // Dismissing hides the suggestion; restore brings it back.
  await callOp(
    ctx(member, `${day}T18:01:00+02:00`),
    "time.suggestion_dismiss",
    {
      date: day,
      fingerprint: meeting.fingerprint,
    },
  );
  const afterDismiss = await callOp(
    ctx(member, `${day}T18:02:00+02:00`),
    "time.suggest_day",
    { date: day },
  );
  expect(
    afterDismiss.suggestions.some((s) => s.fingerprint === meeting.fingerprint),
  ).toBe(false);
  expect(await countEntries()).toBe(beforeCount);

  await callOp(
    ctx(member, `${day}T18:03:00+02:00`),
    "time.suggestion_dismiss",
    {
      date: day,
      fingerprint: meeting.fingerprint,
      restore: true,
    },
  );

  // Accepting explicitly via time.add writes the entry and removes it from suggestions.
  await callOp(ctx(member, `${day}T18:04:00+02:00`), "time.add", {
    project: meeting.project?.slug,
    start: meeting.startedAt,
    end: meeting.endedAt,
    description: meeting.description,
  });
  expect(await countEntries()).toBe(beforeCount + 1);
  const afterAccept = await callOp(
    ctx(member, `${day}T18:05:00+02:00`),
    "time.suggest_day",
    { date: day },
  );
  expect(
    afterAccept.suggestions.some((s) => s.fingerprint === meeting.fingerprint),
  ).toBe(false);
  if (!englishRun) throw new Error("Missing agent run suggestion");
  const acceptedRun = await callOp(at, "time.add", {
    task: englishRun.task?.num,
    start: englishRun.startedAt,
    end: englishRun.endedAt,
    description: englishRun.description,
    suggestion: englishRun.fingerprint,
  });
  expect(acceptedRun.description).toBe(germanRun?.description);
  await callOp(ctx(owner, `${day}T18:06:00+02:00`), "language.set", {
    workspace: true,
    language: "en",
  });
});

it("books a suggestion accepted twice once and skips one that tracked time now covers", async () => {
  const day = "2026-09-22";
  const at = ctx(member, `${day}T18:00:00+02:00`);
  registerSignalProvider({
    id: "test_retry",
    async collect({ date }) {
      if (date !== day) return [];
      return [
        ["retry:review", "09:00", "10:00", "Review"],
        ["retry:call", "09:30", "10:30", "Kundenanruf"],
      ].map(([fingerprint, from, to, title]) => ({
        fingerprint,
        sourceKind: "calendar",
        title,
        evidence: "Kalendereintrag",
        startedAt: `${date}T${from}:00+02:00`,
        endedAt: `${date}T${to}:00+02:00`,
        projectId: null,
        taskId: null,
        description: title,
      }));
    },
  });
  const { suggestions } = await callOp(at, "time.suggest_day", { date: day });
  const accept = (fingerprint: string) => {
    const item = suggestions.find((s) => s.fingerprint === fingerprint);
    if (!item) throw new Error(`No suggestion ${fingerprint}`);
    return callOp(at, "time.add", {
      project: "alpha",
      start: item.startedAt,
      end: item.endedAt,
      description: item.description,
      suggestion: item.fingerprint,
    });
  };
  const booked = () =>
    database.db
      .select({ id: schema.timeEntry.id })
      .from(schema.timeEntry)
      .where(eq(schema.timeEntry.actorId, member.id))
      .then((rows) => rows.length);
  const before = await booked();

  // The reply to the first accept is lost; the client sends it again.
  const first = await accept("retry:review");
  const replay = await accept("retry:review");
  expect(first).not.toHaveProperty("existing");
  expect(replay).toMatchObject({ id: first.id, existing: true });
  expect(await booked()).toBe(before + 1);

  // The call overlaps what was just booked: rechecked when it is written.
  await expect(accept("retry:call")).rejects.toMatchObject({
    code: "conflict",
  });
  expect(await booked()).toBe(before + 1);
});
