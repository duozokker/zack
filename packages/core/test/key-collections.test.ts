import { randomBytes } from "node:crypto";
import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { type Call, runKey } from "../../cli/src/keys.ts";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";

/**
 * One collection per project: every project keeps its own DATABASE_URL,
 * and running a project gets exactly its own environment. All values are
 * made up.
 */
let database: Awaited<ReturnType<typeof createTestDb>>;
let lead: Actor, dev: Actor, bot: Actor;
let now = new Date();
const jobs: Promise<void>[] = [];
function client(actor: Actor): Call {
  const ctx = (): OpContext => ({
    db: database.db,
    actor,
    via: "api",
    now,
    background: (job) => jobs.push(job),
  });
  return (name, input) => callOp(ctx(), name, input);
}
beforeAll(async () => {
  database = await createTestDb();
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  const users = await database.db
    .insert(schema.user)
    .values(
      ["lead", "dev"].map((id) => ({
        id,
        name: id,
        email: `${id}@example.test`,
      })),
    )
    .returning();
  lead = await provisionActor(database.db, users[0]);
  dev = await provisionActor(database.db, users[1]);
  await enableTestAreas(database.db);
  await client(dev)("agent.create", { handle: "dev-bot" });
  [bot] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "dev-bot"));
}, 30000);
afterAll(async () => {
  await Promise.all(jobs);
  await database?.close();
  vi.unstubAllEnvs();
});

const values = {
  orchard: {
    DATABASE_URL: "demo-orchard-db",
    STRIPE_SECRET_KEY: "demo-orchard-pay",
  },
  workshop: {
    DATABASE_URL: "demo-workshop-db",
    RESEND_API_KEY: "demo-workshop-mail",
  },
};
/** A program that prints its environment's two names, for runKey. */
const printEnv = (names: string[]) => [
  process.execPath,
  "-e",
  `process.exit(${JSON.stringify(names)}.map(n => process.env[n] ?? "-").join(",") === process.argv[1] ? 0 : 1)`,
];
async function cards(batch: string) {
  return (await database.db.select().from(schema.request)).filter(
    (r) => r.approval?.review?.batch === batch,
  );
}

it("keeps the same name apart in two collections, by request, grant and run", async () => {
  const d = client(dev),
    b = client(bot);
  // Two projects of one person, both with DATABASE_URL; aliases repeat too.
  await d("key.create", {
    bundle: "orchard",
    purpose: "Projekt Orchard",
    variables: Object.keys(values.orchard),
    aliases: { db: "DATABASE_URL" },
  });
  await d("key.create", {
    bundle: "workshop",
    purpose: "Projekt Workshop",
    variables: Object.keys(values.workshop),
    aliases: { db: "DATABASE_URL" },
  });
  // Importing a project's .env into its collection never collides.
  for (const [bundle, entries] of Object.entries(values))
    await d("key.import", {
      bundle,
      entries: Object.entries(entries).map(([name, credential]) => ({
        name,
        credential,
      })),
    });
  // Without a collection a shared name is refused with both named.
  const both =
    "DATABASE_URL is in orchard and workshop. Name one: orchard/DATABASE_URL or workshop/DATABASE_URL.";
  await expect(
    d("key.set", { name: "DATABASE_URL", credential: "demo-where" }),
  ).rejects.toThrow(both);
  await expect(d("key.versions", { name: "DATABASE_URL" })).rejects.toThrow(
    both,
  );
  for (const name of ["DATABASE_URL", "db"])
    await expect(
      b("key.request", { name, reason: "Projekt starten", minutes: 5 }),
    ).rejects.toThrow(`${name} is in orchard and workshop.`);
  // Each collection has its own value.
  for (const [bundle, entries] of Object.entries(values))
    expect(
      (
        await d("key.reveal", {
          name: `${bundle}/DATABASE_URL`,
          intent: "reveal",
        })
      ).value,
    ).toBe(entries.DATABASE_URL);
  expect((await d("key.get", { name: "workshop/db" })).ref).toBe(
    "workshop/DATABASE_URL",
  );

  // Ask for a whole collection: the card offers each key as collection/NAME.
  const asked = await b("key.request", {
    name: "orchard",
    reason: "Orchard lokal starten",
    minutes: 10,
  });
  const [card] = await cards(asked.id);
  expect(card.approval?.review?.keys).toEqual([
    "orchard/DATABASE_URL",
    "orchard/STRIPE_SECRET_KEY",
  ]);
  expect(card.approval?.review?.card?.items).toMatchObject([
    { bundle: "orchard", keys: ["DATABASE_URL", "STRIPE_SECRET_KEY"] },
  ]);
  await d("request.answer", { id: card.id, verdict: "yes" });
  const status = await b("key.status", { id: asked.id });
  expect(status.items).toMatchObject([
    {
      collection: "orchard",
      selected: ["orchard/DATABASE_URL", "orchard/STRIPE_SECRET_KEY"],
      run: ["orchard"],
    },
  ]);
  expect(status.summary).toContain(
    "Next: zack keys run orchard -- your-program.",
  );

  // Run the project with its environment: every value under its real name.
  expect(
    await runKey(
      b,
      ["orchard"],
      [
        ...printEnv(["DATABASE_URL", "STRIPE_SECRET_KEY", "RESEND_API_KEY"]),
        "demo-orchard-db,demo-orchard-pay,-",
      ],
    ),
  ).toBe(0);
  // A grant for orchard never opens workshop, by any name.
  await expect(
    b("key.fetch", { names: ["workshop/DATABASE_URL"] }),
  ).rejects.toThrow("No grant for workshop/DATABASE_URL");
  await expect(b("key.fetch", { names: ["workshop"] })).rejects.toThrow(
    "No grant",
  );
  await expect(b("key.fetch", { names: ["RESEND_API_KEY"] })).rejects.toThrow(
    "No grant",
  );
  // The bare name is unique among what was granted, so it means orchard.
  expect((await b("key.fetch", { names: ["DATABASE_URL"] })).values).toEqual({
    DATABASE_URL: "demo-orchard-db",
  });

  // Now workshop's DATABASE_URL too: each program gets its own.
  const second = await b("key.request", {
    name: "workshop/DATABASE_URL",
    reason: "Workshop-Migration testen",
    minutes: 10,
  });
  const [workshopCard] = await cards(second.id);
  expect(workshopCard.approval?.review?.keys).toEqual([
    "workshop/DATABASE_URL",
  ]);
  await d("request.answer", {
    id: workshopCard.id,
    verdict: "yes",
    approvedKeys: ["workshop/DATABASE_URL"],
  });
  expect(
    await runKey(
      b,
      ["workshop/DATABASE_URL"],
      [
        ...printEnv(["DATABASE_URL", "STRIPE_SECRET_KEY"]),
        "demo-workshop-db,-",
      ],
    ),
  ).toBe(0);
  expect(
    await runKey(
      b,
      ["orchard"],
      [...printEnv(["DATABASE_URL"]), "demo-orchard-db"],
    ),
  ).toBe(0);
  // Now the bare name is ambiguous, and one run never mixes two projects.
  await expect(b("key.fetch", { names: ["DATABASE_URL"] })).rejects.toThrow(
    "DATABASE_URL is granted in orchard and workshop. Name one: orchard/DATABASE_URL or workshop/DATABASE_URL.",
  );
  await expect(
    b("key.fetch", { names: ["orchard", "workshop/DATABASE_URL"] }),
  ).rejects.toThrow("DATABASE_URL would come from orchard and workshop.");

  // key.leases shows each grant with its collection.
  const leases = await d("key.leases", {});
  expect(leases.map((l) => [l.collection, l.keys]).sort()).toEqual([
    ["orchard", ["orchard/DATABASE_URL", "orchard/STRIPE_SECRET_KEY"]],
    ["workshop", ["workshop/DATABASE_URL"]],
  ]);
  // Ending a grant names what to change at the provider, with its collection.
  const orchardLease = leases.find((l) => l.collection === "orchard");
  if (!orchardLease) throw new Error("Missing orchard grant");
  expect((await d("key.end", { id: orchardLease.lease.id })).rotate).toEqual([
    "orchard/DATABASE_URL",
    "orchard/STRIPE_SECRET_KEY",
  ]);
  // workshop's grant is untouched by the end of orchard's.
  expect(
    (await b("key.fetch", { names: ["workshop/DATABASE_URL"] })).values,
  ).toEqual({ DATABASE_URL: "demo-workshop-db" });
  // One request for both: key.status gives one run per collection, since
  // a single process cannot hold two DATABASE_URL.
  const both2 = await b("key.request", {
    names: ["orchard", "workshop/DATABASE_URL"],
    reason: "Beide Projekte prüfen",
    minutes: 10,
  });
  for (const c of await cards(both2.id))
    await d("request.answer", { id: c.id, verdict: "yes" });
  const next = (await b("key.status", { id: both2.id })).summary;
  expect(next).toContain("zack keys run orchard -- your-program");
  expect(next).toContain("zack keys run workshop/DATABASE_URL -- your-program");
  expect(next).toContain("One run per collection: they share a name.");
  expect(next).not.toMatch(
    /run (orchard workshop|workshop\/DATABASE_URL orchard)/,
  );
});

it("refuses a move onto a name the collection has, and lets a personal collection share a name", async () => {
  const d = client(dev);
  await expect(
    d("key.move", { name: "orchard/DATABASE_URL", to: "workshop" }),
  ).rejects.toThrow(
    "workshop already has DATABASE_URL; a name is unique within its collection. Erase workshop/DATABASE_URL first, or move it to another collection.",
  );
  // A name the target lacks moves, value and all.
  await d("key.move", {
    name: "STRIPE_SECRET_KEY",
    bundle: "orchard",
    to: "workshop",
  });
  expect(
    (
      await d("key.reveal", {
        name: "workshop/STRIPE_SECRET_KEY",
        intent: "reveal",
      })
    ).value,
  ).toBe("demo-orchard-pay");
  // A person's own collection can hold a name a shared one also has.
  await d("key.set", {
    name: "personal/DATABASE_URL",
    credential: "demo-own-db",
  });
  expect(
    (await d("key.reveal", { name: "personal/DATABASE_URL", intent: "reveal" }))
      .value,
  ).toBe("demo-own-db");
  await expect(d("key.versions", { name: "DATABASE_URL" })).rejects.toThrow(
    "DATABASE_URL is in orchard, workshop and personal. Name one: orchard/DATABASE_URL, workshop/DATABASE_URL or personal/DATABASE_URL.",
  );
  // Another person never sees that personal name, so for them it is not ambiguous.
  const l = client(lead);
  await l("key.create", {
    bundle: "lead-tools",
    purpose: "Eigene Werkzeuge",
    variables: ["TOOL_KEY"],
  });
  await l("key.set", {
    name: "personal/TOOL_KEY",
    credential: "demo-lead-own",
  });
  expect((await d("key.list", {})).map((b) => b.collection).sort()).toEqual([
    "lead-tools",
    "orchard",
    "personal",
    "workshop",
  ]);
});

it("still approves a card from before collections, which offered bare names", async () => {
  const d = client(dev),
    b = client(bot);
  now = new Date(+now + 3600000);
  const asked = await b("key.request", {
    name: "workshop/RESEND_API_KEY",
    reason: "Mailversand testen",
    minutes: 5,
  });
  const [card] = await cards(asked.id);
  // What an upgraded database holds: the review lists bare names.
  const approval = card.approval;
  if (!approval?.review) throw new Error("Missing review");
  await database.db
    .update(schema.request)
    .set({
      approval: {
        ...approval,
        review: { ...approval.review, keys: ["RESEND_API_KEY"] },
      },
    })
    .where(eq(schema.request.id, card.id));
  await d("request.answer", {
    id: card.id,
    verdict: "yes",
    approvedKeys: ["RESEND_API_KEY"],
  });
  expect((await b("key.status", { id: asked.id })).approved).toEqual([
    "workshop/RESEND_API_KEY",
  ]);
  expect((await b("key.fetch", { names: ["RESEND_API_KEY"] })).values).toEqual({
    RESEND_API_KEY: "demo-workshop-mail",
  });
});

it("reserves personal for each person's own collection, and nothing else", async () => {
  const d = client(dev),
    b = client(bot);
  for (const bundle of ["personal", `personal-${dev.id}`])
    await expect(
      d("key.create", {
        bundle,
        purpose: "Geteilt",
        variables: ["SHARED_KEY"],
      }),
    ).rejects.toThrow(
      `${bundle} is reserved for each person's own collection. Name a shared collection after its project, like orchard.`,
    );
  // Any other word after personal- is an ordinary project name.
  await d("key.create", {
    bundle: "personal-abteilung",
    purpose: "Abteilung",
    variables: ["ABTEILUNG_KEY"],
  });
  // A shared collection called personal from before the reservation: it
  // stays listed, and personal still means the caller's own collection.
  await database.db.insert(schema.keyBundle).values({
    name: "personal",
    ownerId: lead.id,
    purpose: "Alt",
    variables: ["LEGACY_KEY"],
    machines: [],
  });
  const listed = await d("key.list", {});
  expect(listed.some((l) => l.collection === "personal" && !l.personal)).toBe(
    true,
  );
  const own = await b("key.request", {
    name: "personal",
    reason: "Eigene Schlüssel",
    minutes: 5,
  });
  const [card] = await cards(own.id);
  expect(card.approval?.review?.keys).not.toContain("personal/LEGACY_KEY");
  await expect(
    b("key.request", {
      name: "personal/LEGACY_KEY",
      reason: "Alter Schlüssel",
      minutes: 5,
    }),
  ).rejects.toThrow("personal has no key LEGACY_KEY.");
  await d("request.answer", { id: card.id, verdict: "no" });
});

it("lets a collection name win over an alias, and never lets another collection's grant stand in for it", async () => {
  const d = client(dev),
    b = client(bot);
  now = new Date(+now + 3600000);
  await d("key.create", {
    bundle: "atelier",
    purpose: "Atelier-Projekt",
    variables: ["ATELIER_DB"],
  });
  await d("key.set", {
    name: "atelier/ATELIER_DB",
    credential: "demo-atelier",
  });
  // Another project whose alias is spelled like the first collection.
  await d("key.create", {
    bundle: "werkstatt",
    purpose: "Werkstatt-Projekt",
    variables: ["SYNC_KEY"],
    aliases: { atelier: "SYNC_KEY" },
  });
  await d("key.set", {
    name: "werkstatt/SYNC_KEY",
    credential: "demo-werkstatt",
  });
  // Never asked: the refusal says so and what to run.
  await expect(b("key.fetch", { names: ["atelier"] })).rejects.toThrow(
    "No grant for atelier. Request it again from here with key.request atelier, a reason and minutes. Pass the card link to your person and wait.",
  );
  // A grant for werkstatt's key, asked through its alias.
  const sync = await b("key.request", {
    name: "werkstatt/atelier",
    reason: "Werkstatt synchronisieren",
    minutes: 30,
  });
  const [syncCard] = await cards(sync.id);
  expect(syncCard.approval?.review?.keys).toEqual(["werkstatt/SYNC_KEY"]);
  await d("request.answer", { id: syncCard.id, verdict: "yes" });
  // `atelier` names the collection, so werkstatt's grant cannot satisfy it.
  await expect(b("key.fetch", { names: ["atelier"] })).rejects.toThrow(
    "No grant for atelier.",
  );
  await expect(
    runKey(b, ["atelier"], [process.execPath, "-e", "process.exit(0)"]),
  ).rejects.toThrow("No grant for atelier.");
  expect(
    (await b("key.fetch", { names: ["werkstatt/atelier"] })).values,
  ).toEqual({ SYNC_KEY: "demo-werkstatt" });
  // Asking for `atelier` asks for the whole collection, not the alias.
  const whole = await b("key.request", {
    name: "atelier",
    reason: "Atelier starten",
    minutes: 30,
  });
  const [wholeCard] = await cards(whole.id);
  expect(wholeCard.approval?.review?.keys).toEqual(["atelier/ATELIER_DB"]);
  await expect(b("key.fetch", { names: ["atelier"] })).rejects.toThrow(
    `atelier still waits for approval. Check key.status ${whole.id}.`,
  );
  await d("request.answer", { id: wholeCard.id, verdict: "no" });
  await expect(b("key.fetch", { names: ["atelier"] })).rejects.toThrow(
    "atelier was refused. Tell your person before you ask again.",
  );
  // Within one collection the same rule: an alias spelled like its own
  // collection still means the whole collection, when asked and when run.
  await d("key.create", {
    bundle: "kueche",
    purpose: "Küchen-Projekt",
    variables: ["KUECHE_KEY", "KUECHE_DB"],
    aliases: { kueche: "KUECHE_KEY" },
  });
  for (const name of ["KUECHE_KEY", "KUECHE_DB"])
    await d("key.set", { name: `kueche/${name}`, credential: `demo-${name}` });
  const kitchen = await b("key.request", {
    name: "kueche",
    reason: "Küche starten",
    minutes: 30,
  });
  const [kitchenCard] = await cards(kitchen.id);
  expect(kitchenCard.approval?.review?.keys).toEqual([
    "kueche/KUECHE_KEY",
    "kueche/KUECHE_DB",
  ]);
  await d("request.answer", { id: kitchenCard.id, verdict: "yes" });
  expect((await b("key.fetch", { names: ["kueche"] })).values).toEqual({
    KUECHE_KEY: "demo-KUECHE_KEY",
    KUECHE_DB: "demo-KUECHE_DB",
  });
  const lease = (await d("key.leases", { bundle: "kueche" }))[0];
  await d("key.end", { id: lease.lease.id });
  await expect(b("key.fetch", { names: ["kueche"] })).rejects.toThrow(
    "The grant for kueche was ended. Request it again from here with key.request kueche, a reason and minutes. Pass the card link to your person and wait.",
  );
});

it("approves a collection/NAME longer than 80 characters on its card", async () => {
  const d = client(dev),
    b = client(bot);
  const bundle = `projekt-${"x".repeat(60)}`;
  const name = `LONG_${"Y".repeat(50)}`;
  await d("key.create", { bundle, purpose: "Lang", variables: [name] });
  await d("key.set", { name: `${bundle}/${name}`, credential: "demo-long" });
  const asked = await b("key.request", {
    name: `${bundle}/${name}`,
    reason: "Langer Name",
    minutes: 5,
  });
  const [card] = await cards(asked.id);
  const ref = `${bundle}/${name}`;
  expect(ref.length).toBeGreaterThan(80);
  expect(card.approval?.review?.keys).toEqual([ref]);
  await d("request.answer", {
    id: card.id,
    verdict: "yes",
    approvedKeys: [ref],
  });
  expect((await b("key.status", { id: asked.id })).approved).toEqual([ref]);
});

it("finds the personal collection's grants by either spelling", async () => {
  const d = client(dev),
    b = client(bot);
  const asked = await b("key.request", {
    name: "personal/DATABASE_URL",
    reason: "Eigene Datenbank",
    minutes: 5,
  });
  const [card] = await cards(asked.id);
  await d("request.answer", { id: card.id, verdict: "yes" });
  for (const bundle of ["personal", `personal-${dev.id}`])
    expect(
      (await d("key.leases", { bundle })).map((l) => l.collection),
    ).toContain("personal");
});

it("keeps an archived collection's name: a reference to it fails, it never falls to an alias", async () => {
  const d = client(dev),
    b = client(bot);
  now = new Date(+now + 3600000);
  await d("key.create", {
    bundle: "garten",
    purpose: "Garten-Projekt",
    variables: ["GARTEN_DB"],
  });
  await d("key.set", { name: "garten/GARTEN_DB", credential: "demo-garten" });
  await d("key.create", {
    bundle: "hof",
    purpose: "Hof-Projekt",
    variables: ["HOF_KEY"],
    aliases: { garten: "HOF_KEY" },
  });
  await d("key.set", { name: "hof/HOF_KEY", credential: "demo-hof" });
  // A grant for the collection garten, and one for hof's key via its alias.
  for (const name of ["garten", "hof/garten"]) {
    const asked = await b("key.request", {
      name,
      reason: "Projekt starten",
      minutes: 30,
    });
    const [card] = await cards(asked.id);
    await d("request.answer", { id: card.id, verdict: "yes" });
  }
  expect((await b("key.fetch", { names: ["garten"] })).values).toEqual({
    GARTEN_DB: "demo-garten",
  });
  await d("key.archive", { bundle: "garten" });
  // garten still names the archived collection, so hof's grant cannot
  // stand in for it: request and run refuse with the reason.
  const archived =
    "garten is archived. Ask its owner, or name another collection's key as collection/NAME.";
  await expect(b("key.fetch", { names: ["garten"] })).rejects.toThrow(archived);
  await expect(
    runKey(b, ["garten"], [process.execPath, "-e", "process.exit(0)"]),
  ).rejects.toThrow(archived);
  await expect(b("key.fetch", { names: ["garten/GARTEN_DB"] })).rejects.toThrow(
    archived,
  );
  await expect(
    b("key.request", { name: "garten", reason: "Nochmal", minutes: 5 }),
  ).rejects.toThrow(archived);
  // The alias stays reachable when qualified, and status says it that way.
  expect((await b("key.fetch", { names: ["hof/garten"] })).values).toEqual({
    HOF_KEY: "demo-hof",
  });
  const [hofLease] = await d("key.leases", { bundle: "hof" });
  const status = await b("key.status", { id: hofLease.lease.batchId });
  expect(status.summary).toContain("zack keys run hof/HOF_KEY -- your-program");
});

it("says a whole-collection request expired once its deadline passed unanswered", async () => {
  const d = client(dev),
    b = client(bot);
  await d("key.create", {
    bundle: "kasse",
    purpose: "Kassen-Projekt",
    variables: ["KASSE_KEY"],
  });
  await d("key.set", { name: "kasse/KASSE_KEY", credential: "demo-kasse" });
  const asked = await b("key.request", {
    name: "kasse",
    reason: "Kasse starten",
    minutes: 30,
  });
  now = new Date(+now + 25 * 3600000);
  expect((await b("key.status", { id: asked.id })).items[0].state).toBe(
    "expired",
  );
  await expect(b("key.fetch", { names: ["kasse"] })).rejects.toThrow(
    /^The request for kasse expired at .+ without an answer\. Request it again from here with key\.request kasse, a reason and minutes\. Pass the card link to your person and wait\.$/,
  );
});

it("filters key.list by query and returns only the fields an agent decides with", async () => {
  const d = client(dev);
  const all = await d("key.list", {});
  expect(all.length).toBeGreaterThan(0);
  const expectedKeys = [
    "access",
    "aliases",
    "alwaysAsk",
    "archived",
    "collection",
    "lowRisk",
    "owner",
    "personal",
    "purpose",
    "variables",
  ];
  for (const row of all) {
    expect(Object.keys(row).sort()).toEqual(expectedKeys);
    expect(row.archived).toBe(false);
  }
  // Collection name
  expect(
    (await d("key.list", { query: "orchard" })).map((b) => b.collection),
  ).toEqual(["orchard"]);
  // Purpose (case-insensitive)
  expect(
    (await d("key.list", { query: "PROJEKT WORKSHOP" })).map(
      (b) => b.collection,
    ),
  ).toEqual(["workshop"]);
  // Key name
  expect(
    (await d("key.list", { query: "STRIPE_SECRET_KEY" })).map(
      (b) => b.collection,
    ),
  ).toEqual(["workshop"]);
  // Service alias (and key names containing "db")
  expect(
    (await d("key.list", { query: "db" })).map((b) => b.collection).sort(),
  ).toEqual(["atelier", "kueche", "orchard", "workshop"]);
  // Service alias that appears neither in collection name, purpose nor variable name
  expect(
    (await d("key.list", { query: "atelier" })).map((b) => b.collection).sort(),
  ).toEqual(["atelier", "werkstatt"]);
  // Multi-term AND across collection + key/alias
  expect(
    (await d("key.list", { query: "orchard db" })).map((b) => b.collection),
  ).toEqual(["orchard"]);
  // Qualified collection/KEY
  expect(
    (await d("key.list", { query: "workshop/RESEND_API_KEY" })).map(
      (b) => b.collection,
    ),
  ).toEqual(["workshop"]);
  // Archived collections stay hidden unless archived: true
  expect(await d("key.list", { query: "garten" })).toEqual([
    expect.objectContaining({ collection: "hof" }),
  ]);
  expect(
    (await d("key.list", { query: "garten", archived: true })).map((b) => [
      b.collection,
      b.archived,
    ]),
  ).toEqual([
    ["garten", true],
    ["hof", false],
  ]);
  // No match
  expect(await d("key.list", { query: "gibt-es-nicht-999" })).toEqual([]);
});
