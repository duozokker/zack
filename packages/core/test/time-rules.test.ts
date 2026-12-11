import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { type Actor, callOp, schema } from "../src/index.ts";

/**
 * Who may read money, absences and other people's timers: the rules the
 * owner-only and person-only operations already have, seen through the
 * workspace-wide reads (time.week, history.list, task.get) as well.
 */
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let mia: Actor;
let ben: Actor;
let miaBot: Actor;
let chefBot: Actor;
const now = "2026-12-08T15:00:00+01:00";
const ctx = (actor: Actor, at = now) => ({
  db: database.db,
  actor,
  via: "api" as const,
  now: new Date(at),
  tz: "Europe/Berlin",
});

beforeAll(async () => {
  database = await createTestDb();
  [owner, mia, ben] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", handle: "chef", name: "Chef" },
      { kind: "human", role: "member", handle: "mia", name: "Mia" },
      { kind: "human", role: "member", handle: "ben", name: "Ben" },
    ])
    .returning();
  [miaBot, chefBot] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "agent", ownerId: mia.id, handle: "mia-bot", name: "Mia Bot" },
      {
        kind: "agent",
        ownerId: owner.id,
        handle: "chef-bot",
        name: "Chef Bot",
      },
    ])
    .returning();
  const client = await callOp(ctx(owner), "client.create", {
    name: "Töpferei Flockentakt",
    address: "Musterstraße 1\n12345 Musterstadt",
  });
  await callOp(ctx(owner), "project.create", {
    slug: "portal",
    name: "Brennplan",
    tier: "beratung",
    client: client.id,
    billable: true,
    hourlyRateCents: 10000,
  });
  await callOp(ctx(mia), "time.add", {
    project: "portal",
    start: "2026-12-07T09:00:00+01:00",
    end: "2026-12-07T11:00:00+01:00",
    description: "Login",
  });
  // A budget set later is checked by the scheduled sweep.
  await callOp(ctx(owner), "project.update", {
    slug: "portal",
    budgetCents: 20000,
  });
  await callOp(ctx(owner), "sweep", {});
  await callOp(ctx(mia), "time.absence_add", {
    kind: "sick",
    from: "2026-12-08",
    to: "2026-12-08",
    note: "Migräne",
  });
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("money", () => {
  it("stays out of a member's time views: no project budget in money", async () => {
    const { entries } = await callOp(ctx(ben), "time.list", { actor: "mia" });
    expect(entries[0].project).toMatchObject({ slug: "portal" });
    expect(entries[0].project).not.toHaveProperty("budgetCents");
    const own = await callOp(ctx(owner), "time.list", { actor: "mia" });
    expect(own.entries[0].project).toHaveProperty("budgetCents", 20000);
  });

  it("budget warnings in money stay in the owner's history", async () => {
    const alert = (rows: { entity: string; after: unknown }[]) =>
      rows.filter(
        (row) =>
          row.entity === "inbox_item" &&
          (row.after as { kind?: string } | null)?.kind === "time_budget",
      );
    const ownerView = await callOp(ctx(owner), "history.list", {
      entity: "inbox_item",
    });
    expect(alert(ownerView).length).toBeGreaterThan(0);
    for (const reader of [mia, ben, miaBot]) {
      const rows = await callOp(ctx(reader), "history.list", {
        entity: "inbox_item",
      });
      expect(alert(rows)).toEqual([]);
    }
  });
});

describe("absences", () => {
  it("someone else's week keeps the hours and leaves out what the absence was", async () => {
    const seen = await callOp(ctx(ben), "time.week", {
      actor: "mia",
      week: "2026-12-07",
    });
    expect(seen.absences.every((absence) => absence === null)).toBe(true);
    const own = await callOp(ctx(mia), "time.week", { week: "2026-12-07" });
    expect(own.absences[1]).toMatchObject({ kind: "sick", note: "Migräne" });
    // The hours a colleague sees are the same: the day has no capacity.
    expect(seen.capacitySeconds).toEqual(own.capacitySeconds);
    expect(seen.totalSeconds).toBe(own.totalSeconds);
    const boss = await callOp(ctx(owner), "time.week", {
      actor: "mia",
      week: "2026-12-07",
    });
    expect(boss.absences[1]).toMatchObject({ kind: "sick" });
  });

  it("are left out of a colleague's history, like time.absence_list", async () => {
    const colleague = await callOp(ctx(ben), "history.list", {
      entity: "time_absence",
    });
    expect(colleague).toEqual([]);
    for (const reader of [mia, miaBot, owner]) {
      const rows = await callOp(ctx(reader), "history.list", {
        entity: "time_absence",
      });
      expect(rows.length).toBe(1);
    }
  });
});

describe("another person's timer", () => {
  it("a member's agent cannot discard the timer its human started", async () => {
    await callOp(ctx(mia, "2026-12-08T06:00:00+01:00"), "time.start", {
      project: "portal",
      description: "Frühschicht",
    });
    await expect(
      callOp(ctx(miaBot, "2026-12-08T21:00:00+01:00"), "time.resolve_runaway", {
        decision: "discard",
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
  });

  it("a timer that is not running away is stopped or deleted, not discarded", async () => {
    await expect(
      callOp(ctx(owner, "2026-12-08T06:10:00+01:00"), "time.resolve_runaway", {
        actor: "mia",
        decision: "discard",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    const running = await callOp(
      ctx(owner, "2026-12-08T06:10:00+01:00"),
      "time.active",
      {},
    );
    expect(running.map((entry) => entry.person.handle)).toContain("mia");
  });

  it("the owner's agent can still resolve a runaway timer of the owner", async () => {
    await callOp(ctx(owner, "2026-12-08T06:00:00+01:00"), "time.start", {
      project: "portal",
    });
    const done = await callOp(
      ctx(chefBot, "2026-12-08T23:00:00+01:00"),
      "time.resolve_runaway",
      { decision: "cut" },
    );
    expect(done.entry?.endedAt).toBeTruthy();
  });
});

describe("an approval", () => {
  it("approves the week the owner looked at, not one changed since", async () => {
    await callOp(ctx(ben), "time.add", {
      project: "portal",
      start: "2026-11-24T09:00:00+01:00",
      end: "2026-11-24T12:00:00+01:00",
      description: "Konzept",
    });
    await callOp(ctx(ben), "time.submit", { week: "2026-11-23" });
    const seen = await callOp(ctx(owner), "time.week", {
      actor: "ben",
      week: "2026-11-23",
    });
    const audited = await callOp(ctx(owner), "time.audit", {
      actor: "ben",
      from: "2026-11-23",
      to: "2026-11-29",
    });
    expect(audited.revision).toBe(seen.revision);
    // Ben adds time to the submitted week after the owner looked.
    await callOp(ctx(ben), "time.add", {
      start: "2026-11-25T09:00:00+01:00",
      end: "2026-11-25T18:00:00+01:00",
      description: "Noch was",
    });
    await expect(
      callOp(ctx(owner), "time.approve", {
        actor: "ben",
        week: "2026-11-23",
        revision: seen.revision,
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    const again = await callOp(ctx(owner), "time.week", {
      actor: "ben",
      week: "2026-11-23",
    });
    const approved = await callOp(ctx(owner), "time.approve", {
      actor: "ben",
      week: "2026-11-23",
      revision: again.revision,
    });
    expect(approved.state).toBe("approved");
  });
});
