import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { type Actor, callOp, schema } from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
const ctx = (actor = owner, at = "2026-12-08T15:00:00+01:00") => ({
  db: database.db,
  actor,
  via: "api" as const,
  now: new Date(at),
  tz: "Europe/Berlin",
});

beforeAll(async () => {
  database = await createTestDb();
  [owner, member] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", handle: "chef", name: "Chef" },
      { kind: "human", role: "member", handle: "mia", name: "Mia" },
    ])
    .returning();
  const client = await callOp(ctx(), "client.create", {
    name: "Töpferei Flockentakt",
  });
  await callOp(ctx(), "project.create", {
    slug: "portal",
    name: "Brennplan",
    tier: "beratung",
    client: client.id,
    billable: true,
    hourlyRateCents: 9500,
  });
  await callOp(ctx(), "project.create", {
    slug: "workshop",
    name: "Workshop",
    tier: "beratung",
    client: client.id,
    billable: true,
  });
  await callOp(ctx(), "project.create", {
    slug: "firma",
    name: "Firma",
    tier: "firma",
  });
  for (const [project, start, end, description] of [
    [
      "portal",
      "2026-12-01T09:00:00+01:00",
      "2026-12-01T11:30:00+01:00",
      "Login",
    ],
    [
      "portal",
      "2026-12-02T09:00:00+01:00",
      "2026-12-02T10:00:00+01:00",
      "Review",
    ],
    [
      "workshop",
      "2026-12-03T13:00:00+01:00",
      "2026-12-03T14:00:00+01:00",
      "Planung",
    ],
    [
      "firma",
      "2026-12-04T09:00:00+01:00",
      "2026-12-04T09:30:00+01:00",
      "Daily",
    ],
  ])
    await callOp(ctx(member), "time.add", { project, start, end, description });
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("target hours", () => {
  it("are off by default: no target in the week, balance says so", async () => {
    const week = await callOp(ctx(member), "time.week", {
      week: "2026-11-30",
    });
    expect(week.target).toBeNull();
    expect(week.totalSeconds).toBe(5 * 3600);
    const balance = await callOp(ctx(member), "time.balance", {
      from: "2026-11-30",
      to: "2026-12-06",
    });
    expect(balance.people[0]).toMatchObject({
      target: false,
      targetMinutes: null,
    });
  });

  it("appear once the person sets them and count against them", async () => {
    const saved = await callOp(ctx(member), "time.preferences_update", {
      targetMinutes: 60,
    });
    expect(saved.targetMinutes).toBe(60);
    const week = await callOp(ctx(member), "time.week", {
      week: "2026-11-30",
    });
    expect(week.target).toEqual([3600, 3600, 3600, 3600, 3600, 0, 0]);
    const balance = await callOp(ctx(member), "time.balance", {
      from: "2026-11-30",
      to: "2026-12-06",
    });
    expect(balance.people[0]).toMatchObject({
      target: true,
      targetSeconds: 5 * 3600,
      trackedSeconds: 5 * 3600,
      balanceSeconds: 0,
    });
  });

  it("can be set by the owner for someone and not by others", async () => {
    await callOp(ctx(owner), "time.preferences_update", {
      actor: "mia",
      targetMinutes: null,
    });
    expect(
      (await callOp(ctx(member), "time.preferences", {})).targetMinutes,
    ).toBeNull();
    await expect(
      callOp(ctx(member), "time.preferences_update", {
        actor: "chef",
        targetMinutes: 480,
      }),
    ).rejects.toThrow();
  });
});

describe("time.favourites", () => {
  it("lists recently tracked projects with area and client", async () => {
    const list = await callOp(ctx(member), "time.favourites", {});
    expect(list.projects.map((project) => project.slug)).toEqual([
      "firma",
      "workshop",
      "portal",
    ]);
    expect(list.projects[1]).toMatchObject({
      tier: "beratung",
      client: { name: "Töpferei Flockentakt" },
    });
    expect(list.recents[0].project).toMatchObject({ tier: "firma" });
    const two = await callOp(ctx(member), "time.favourites", {
      projectLimit: 2,
    });
    expect(two.projects).toHaveLength(2);
  });
});

describe("time.invoice_draft", () => {
  it("gathers positions, totals, what is missing and the next call", async () => {
    const draft = await callOp(ctx(), "time.invoice_draft", {
      client: "Töpferei Flockentakt",
    });
    expect(draft.from).toBe("2026-12-01");
    expect(draft.to).toBe("2026-12-03");
    expect(draft.positions).toEqual([
      expect.objectContaining({
        project: { slug: "portal", name: "Brennplan" },
        rateCents: 9500,
        hours: 3.5,
        amountCents: 33250,
        entries: 2,
      }),
      expect.objectContaining({
        project: { slug: "workshop", name: "Workshop" },
        rateCents: null,
        hours: 1,
        amountCents: 0,
      }),
    ]);
    expect(draft.totals).toEqual({
      hours: 4.5,
      roundedSeconds: 4.5 * 3600,
      amountCents: 33250,
    });
    expect(draft.missing).toEqual(["address", "rate:workshop"]);
    expect(draft.entryIds).toHaveLength(3);
    expect(draft.afterwards.op).toBe("time.invoice");
  });

  it("is complete once address and rate are set, and empties after invoicing", async () => {
    await callOp(ctx(), "client.update", {
      client: "Töpferei Flockentakt",
      address: "Musterstraße 1\n12345 Musterstadt",
    });
    await callOp(ctx(), "project.update", {
      slug: "workshop",
      hourlyRateCents: 12000,
    });
    await callOp(ctx(), "time.rerate", {
      from: "2026-12-01",
      to: "2026-12-08",
      project: "workshop",
    });
    const draft = await callOp(ctx(), "time.invoice_draft", {
      client: "Töpferei Flockentakt",
    });
    expect(draft.missing).toEqual([]);
    expect(draft.totals.amountCents).toBe(33250 + 12000);
    expect(draft.client?.address).toBe("Musterstraße 1\n12345 Musterstadt");
    await callOp(ctx(), "time.invoice", {
      ref: "RE-1",
      ids: draft.entryIds,
      revision: draft.revision,
    });
    const after = await callOp(ctx(), "time.invoice_draft", {
      client: "Töpferei Flockentakt",
    });
    expect(after.positions).toEqual([]);
    expect(after.entryIds).toEqual([]);
  });

  it("is for the owner only", async () => {
    await expect(
      callOp(ctx(member), "time.invoice_draft", {
        client: "Töpferei Flockentakt",
      }),
    ).rejects.toThrow();
  });
});

describe("a timer without a project", () => {
  it("starts and stops; the project is asked for when the week is handed in", async () => {
    await callOp(ctx(), "time.settings_update", { requireProject: true });
    const at = (time: string) => ctx(member, `2026-11-24T${time}:00+01:00`);
    const task = await callOp(at("08:55"), "task.create", {
      title: "Lichtprobe vorbereiten",
      assignee: "mia",
    });
    const started = await callOp(at("09:00"), "time.start", {
      task: task.num,
    });
    expect(started.entry.project).toBeNull();
    await callOp(at("10:00"), "time.stop", {});
    await expect(
      callOp(ctx(member), "time.submit", { week: "2026-11-23" }),
    ).rejects.toThrow("project before submitting");
    await callOp(ctx(member), "time.bulk_update", {
      ids: [started.entry.id],
      project: "firma",
      task: null,
    });
    const week = await callOp(ctx(member), "time.submit", {
      week: "2026-11-23",
    });
    expect(week.state).toBe("submitted");
  });
});
