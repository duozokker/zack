import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { type Actor, callOp, schema } from "../src/index.ts";

/**
 * One invoice bills one fixed set of entries: the draft shows it, the
 * attachment exports it, the hand-off holds it and the marking freezes it.
 */
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let mia: Actor;
const now = "2026-12-08T15:00:00+01:00";
const ctx = (actor = owner, at = now) => ({
  db: database.db,
  actor,
  via: "api" as const,
  now: new Date(at),
  tz: "Europe/Berlin",
});
const add = (project: string, start: string, end: string) =>
  callOp(ctx(mia), "time.add", { project, start, end, description: project });

async function client(name: string, slug: string, rate: number | null) {
  const row = await callOp(ctx(), "client.create", {
    name,
    address: "Musterstraße 1\n12345 Musterstadt",
  });
  await callOp(ctx(), "project.create", {
    slug,
    name,
    tier: "beratung",
    client: row.id,
    billable: true,
    ...(rate === null ? {} : { hourlyRateCents: rate }),
  });
  return row;
}

beforeAll(async () => {
  database = await createTestDb();
  [owner, mia] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", handle: "chef", name: "Chef" },
      { kind: "human", role: "member", handle: "mia", name: "Mia" },
    ])
    .returning();
  await database.db.insert(schema.actor).values([
    { kind: "agent", ownerId: owner.id, handle: "chef-bot", name: "Chef Bot" },
    { kind: "agent", ownerId: mia.id, handle: "mia-bot", name: "Mia Bot" },
  ]);
  await callOp(ctx(), "language.set", { language: "de", workspace: true });
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("the hand-off", () => {
  it("gives an owner's agent a task without figures and holds the entries once", async () => {
    await client("Flockentakt", "flockentakt", 10000);
    await add(
      "flockentakt",
      "2026-12-01T09:00:00+01:00",
      "2026-12-01T11:00:00+01:00",
    );
    const second = await add(
      "flockentakt",
      "2026-12-02T09:00:00+01:00",
      "2026-12-02T10:00:00+01:00",
    );
    const { revision, client: flockentakt } = await callOp(
      ctx(),
      "time.invoice_draft",
      { client: "Flockentakt" },
    );
    await expect(
      callOp(ctx(), "time.invoice_handoff", {
        client: "Flockentakt",
        agent: "mia-bot",
        revision,
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
    const first = await callOp(ctx(), "time.invoice_handoff", {
      client: "Flockentakt",
      agent: "chef-bot",
      revision,
    });
    expect(first).toMatchObject({ reused: false, entries: 2 });
    const again = await callOp(ctx(), "time.invoice_handoff", {
      client: "Flockentakt",
      agent: "chef-bot",
      revision,
    });
    expect(again).toMatchObject({ reused: true, claim: first.claim });

    // A member reads the task: what to do, not what it is worth.
    const task = await callOp(ctx(mia), "task.get", {
      id: `Z-${first.claim?.num}`,
    });
    // The text names the client and the period, never an id: a random id
    // could look like a figure ("300" sits in about one UUID in 200).
    expect(`${task.title}\n${task.body}`).not.toMatch(/€|\d+,\d\d|300/);
    expect(flockentakt?.id).toBeTruthy();
    expect(task.body).not.toContain(flockentakt?.id);
    // The draft takes the name; below it returns what the hand-off holds.
    expect(task.body).toContain(
      '`time.invoice_draft` mit `client` "Flockentakt"',
    );

    // Held: no edits, no new rate, no other invoice.
    await expect(
      callOp(ctx(), "time.update", { id: second.id, description: "anders" }),
    ).rejects.toMatchObject({ code: "conflict" });
    await callOp(ctx(), "project.update", {
      slug: "flockentakt",
      hourlyRateCents: 12000,
    });
    await callOp(ctx(), "time.rerate", {
      from: "2026-12-01",
      to: "2026-12-08",
      project: "flockentakt",
    });
    const single = await callOp(ctx(), "time.invoice_draft", {
      ids: [second.id],
    });
    await expect(
      callOp(ctx(), "time.invoice", {
        ...single.afterwards.input,
        ref: "RE-0",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("hand-off holds"),
    });
    await callOp(ctx(), "time.settings_update", { roundingMinutes: 15 });
    const held = await callOp(ctx(), "time.invoice_draft", {
      client: "Flockentakt",
    });
    expect(held.totals.amountCents).toBe(30000);
    expect(held.afterwards.input).toEqual({
      ref: "<Rechnungsnummer>",
      claim: `Z-${first.claim?.num}`,
      revision: held.revision,
    });

    // The agent finishes it at the held figures, with the draft's revision.
    const done = await callOp(ctx(), "time.invoice", {
      ref: "RE-1",
      claim: `Z-${first.claim?.num}`,
      revision: held.revision,
    });
    expect(done.count).toBe(2);
    const [invoice] = await callOp(ctx(), "time.invoices", {});
    expect(invoice).toMatchObject({ ref: "RE-1", amountCents: 30000 });
    const after = await callOp(ctx(), "time.invoice_draft", {
      client: "Flockentakt",
    });
    expect(after.entryIds).toEqual([]);
    await callOp(ctx(), "time.settings_update", { roundingMinutes: 0 });
  });

  it("writes the same short task for a person or an agent, however long the client's name", async () => {
    const { eq } = await import("drizzle-orm");
    const [bot] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, "chef-bot"));
    // The longest name a client may have; the long text is the address.
    const longName = (suffix: string) =>
      `${"Genossenschaft für nachhaltige Quartiersarbeit und Nachbarschaftshilfe am Musterhof ".repeat(2).slice(0, 119)}${suffix}`;
    const address =
      `Zu Händen der Buchhaltung\n${"Gebäude C, dritter Stock, Eingang über den Hof. ".repeat(40)}`.slice(
        0,
        1500,
      );
    for (const [suffix, by] of [
      ["A", bot],
      ["P", owner],
    ] as const) {
      const name = longName(suffix);
      expect(Array.from(name)).toHaveLength(120);
      const row = await callOp(ctx(), "client.create", { name, address });
      await callOp(ctx(), "project.create", {
        slug: `musterhof-${suffix.toLowerCase()}`,
        name: `Musterhof ${suffix}`,
        tier: "beratung",
        client: row.id,
        billable: true,
        hourlyRateCents: 9000,
      });
      await add(
        `musterhof-${suffix.toLowerCase()}`,
        "2026-12-04T09:00:00+01:00",
        "2026-12-04T10:00:00+01:00",
      );
      const draft = await callOp(ctx(by), "time.invoice_draft", {
        client: row.id,
      });
      // The full address lives on the draft, not in the task.
      expect(draft.client?.address).toBe(address);
      const handed = await callOp(ctx(by), "time.invoice_handoff", {
        client: row.id,
        agent: "chef-bot",
        revision: draft.revision,
      });
      const task = await callOp(ctx(), "task.get", {
        id: `Z-${handed.claim?.num}`,
      });
      expect(Array.from(task.title).length).toBeLessThanOrEqual(120);
      expect(task.title).toMatch(/^Rechnung für Genossenschaft .*…$/);
      expect(task.body).toContain(`Rechnung für ${name} schreiben`);
      expect(task.body).toContain(
        "Leistungszeitraum 4.12.2026 – 4.12.2026, 1 Eintrag.",
      );
      expect(task.body).not.toContain("Gebäude C");
      expect(Array.from(task.body ?? "").length).toBeLessThanOrEqual(800);
    }
  });
});

describe("one set for draft, attachment and marking", () => {
  it("leaves out an entry the range cuts through and names it", async () => {
    await client("Atelier", "atelier", 10000);
    const across = await add(
      "atelier",
      "2026-11-30T23:30:00+01:00",
      "2026-12-01T00:30:00+01:00",
    );
    await add(
      "atelier",
      "2026-12-02T10:00:00+01:00",
      "2026-12-02T11:00:00+01:00",
    );
    const draft = await callOp(ctx(), "time.invoice_draft", {
      client: "Atelier",
      from: "2026-12-01",
      to: "2026-12-31",
    });
    expect(draft.boundary).toEqual([across.id]);
    expect(draft.entryIds).not.toContain(across.id);
    expect(draft.totals.amountCents).toBe(10000);
    expect(draft.export.input.ids).toEqual(draft.entryIds);
  });

  it("bills at most 500 entries and says how many wait for the next invoice", async () => {
    const viel = await client("Viel", "viel", 6000);
    const [project] = await database.db
      .select()
      .from(schema.project)
      .where((await import("drizzle-orm")).eq(schema.project.slug, "viel"));
    expect(project.clientId).toBe(viel.id);
    const start = Date.parse("2026-10-01T08:00:00+02:00");
    await database.db.insert(schema.timeEntry).values(
      Array.from({ length: 501 }, (_, i) => ({
        actorId: mia.id,
        createdBy: mia.id,
        projectId: project.id,
        description: `Posten ${i}`,
        startedAt: new Date(start + i * 3_600_000).toISOString(),
        endedAt: new Date(start + i * 3_600_000 + 600_000).toISOString(),
        billable: true,
        rateCents: 6000,
        source: "manual" as const,
      })),
    );
    const draft = await callOp(ctx(), "time.invoice_draft", { client: "Viel" });
    expect(draft.entryIds).toHaveLength(500);
    expect(draft.remaining).toBe(1);
    expect(draft.export.input.ids).toEqual(draft.entryIds);
    // 500 × 10 minutes: 83,33 hours × 60 € on the invoice.
    expect(draft.totals).toMatchObject({ hours: 83.33, amountCents: 499980 });
    const done = await callOp(ctx(), "time.invoice", {
      ...draft.afterwards.input,
      ref: "RE-2",
    });
    expect(done.count).toBe(500);
    const next = await callOp(ctx(), "time.invoice_draft", { client: "Viel" });
    expect(next.entryIds).toHaveLength(1);
    expect(next.remaining).toBe(0);
  });

  it("computes each line as an invoice does and freezes shares that add up", async () => {
    await client("Cent", "cent", 1005);
    await add("cent", "2026-12-03T09:00:00+01:00", "2026-12-03T09:06:00+01:00");
    await add("cent", "2026-12-03T10:00:00+01:00", "2026-12-03T10:06:00+01:00");
    const draft = await callOp(ctx(), "time.invoice_draft", { client: "Cent" });
    expect(draft.positions[0]).toMatchObject({ hours: 0.2, amountCents: 201 });
    expect(draft.totals.amountCents).toBe(201);
    const proof = await callOp(ctx(), "time.export", {
      ...draft.export.input,
      format: "csv",
    });
    expect(proof.text).toContain('Gesamtsumme;;"0,20";;"2,01"');
    await callOp(ctx(), "time.invoice", {
      ...draft.afterwards.input,
      ref: "RE-3",
    });
    const invoices = await callOp(ctx(), "time.invoices", {});
    expect(invoices.find((item) => item.ref === "RE-3")?.amountCents).toBe(201);
  });

  it("asks for a rate before invoicing and fills it into an approved week", async () => {
    await client("Ohne Satz", "ohne", null);
    await add("ohne", "2026-11-24T09:00:00+01:00", "2026-11-24T10:00:00+01:00");
    await callOp(ctx(mia), "time.submit", { week: "2026-11-23" });
    await callOp(ctx(), "time.approve", { actor: "mia", week: "2026-11-23" });
    const draft = await callOp(ctx(), "time.invoice_draft", {
      client: "Ohne Satz",
    });
    expect(draft.missing).toEqual(["rate:ohne"]);
    await expect(
      callOp(ctx(), "time.invoice", { ...draft.afterwards.input, ref: "RE-4" }),
    ).rejects.toMatchObject({ code: "conflict" });
    await callOp(ctx(), "project.update", {
      slug: "ohne",
      hourlyRateCents: 8000,
    });
    await callOp(ctx(), "time.rerate", {
      from: draft.from,
      to: draft.to,
      project: "ohne",
    });
    const rated = await callOp(ctx(), "time.invoice_draft", {
      client: "Ohne Satz",
    });
    expect(rated.missing).toEqual([]);
    expect(rated.totals.amountCents).toBe(8000);
    const week = await callOp(ctx(mia), "time.week", { week: "2026-11-23" });
    expect(week.state).toBe("approved");
    expect(week.totalSeconds).toBe(3600);
  });
});

describe("what the owner saw is what is handed off or billed", () => {
  const changed = { code: "conflict", message: expect.stringMatching(/look/i) };

  it("refuses a hand-off when time was added after the draft", async () => {
    await client("Studio", "studio", 9000);
    await add(
      "studio",
      "2026-12-04T09:00:00+01:00",
      "2026-12-04T10:00:00+01:00",
    );
    const seen = await callOp(ctx(), "time.invoice_draft", {
      client: "Studio",
    });
    const late = await add(
      "studio",
      "2026-12-04T11:00:00+01:00",
      "2026-12-04T11:30:00+01:00",
    );
    await expect(
      callOp(ctx(), "time.invoice_handoff", {
        client: "Studio",
        agent: "chef-bot",
        revision: seen.revision,
      }),
    ).rejects.toMatchObject(changed);
    const again = await callOp(ctx(), "time.invoice_draft", {
      client: "Studio",
    });
    expect(again.entryIds).toContain(late.id);
    expect(again.claim).toBeNull();
    const handed = await callOp(ctx(), "time.invoice_handoff", {
      client: "Studio",
      agent: "chef-bot",
      revision: again.revision,
    });
    expect(handed).toMatchObject({ reused: false, entries: 2 });

    // The owner's agent finishes it from the draft, revision included.
    const held = await callOp(ctx(), "time.invoice_draft", {
      client: "Studio",
    });
    expect(held.afterwards.input).toMatchObject({ revision: held.revision });
    const done = await callOp(ctx(), "time.invoice", {
      ...held.afterwards.input,
      ref: "RE-7",
    });
    expect(done.count).toBe(2);
  });

  it("freezes a selection at the figure its confirmation showed", async () => {
    await client("Minute", "minute", 6000);
    const five = await add(
      "minute",
      "2026-12-04T13:00:00+01:00",
      "2026-12-04T13:05:00+01:00",
    );
    const shown = await callOp(ctx(), "time.invoice_draft", {
      ids: [five.id],
    });
    // An invoice bills 0,08 Std. × 60 €, not five minutes at 1 € each.
    expect(shown.totals.amountCents).toBe(480);
    await callOp(ctx(), "time.invoice", {
      ...shown.afterwards.input,
      ref: "RE-8",
    });
    const [invoice] = (await callOp(ctx(), "time.invoices", {})).filter(
      (item) => item.ref === "RE-8",
    );
    expect(invoice.amountCents).toBe(shown.totals.amountCents);
  });

  it("refuses a marking when an entry's description changed after the draft", async () => {
    await client("Text", "text", 6000);
    const entry = await add(
      "text",
      "2026-12-04T15:00:00+01:00",
      "2026-12-04T16:00:00+01:00",
    );
    const seen = await callOp(ctx(), "time.invoice_draft", { client: "Text" });
    await callOp(ctx(mia), "time.update", {
      id: entry.id,
      description: "Etwas anderes",
    });
    await expect(
      callOp(ctx(), "time.invoice", { ...seen.afterwards.input, ref: "RE-9" }),
    ).rejects.toMatchObject(changed);
    const again = await callOp(ctx(), "time.invoice_draft", { client: "Text" });
    const done = await callOp(ctx(), "time.invoice", {
      ...again.afterwards.input,
      ref: "RE-9",
    });
    expect(done.count).toBe(1);
  });
});
