import { readFileSync } from "node:fs";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  EventBus,
  invokeOpWithEvents,
  languageHint,
  languageOfActor,
  languageOfEmail,
  type OpContext,
  provisionActor,
  schema,
  workspaceLanguage,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
let agent: Actor;
const send = vi.fn<NonNullable<OpContext["push"]>["send"]>();
const jobs: Promise<void>[] = [];
const context = (actor: Actor): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now: new Date("2026-12-07T12:00:00Z"),
  push: { publicKey: "test-key", origin: "https://zack.example.test", send },
  background: (job) => jobs.push(job),
});
const fresh = async (actor: Actor) =>
  (await database.db.select().from(schema.actor)).find(
    (a) => a.id === actor.id,
  ) as Actor;

beforeAll(async () => {
  database = await createTestDb();
  const accounts = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Workspace Owner", email: "owner@example.test" },
      { id: "toni", name: "Toni Hartwig", email: "toni@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, accounts[0]);
  member = await provisionActor(database.db, accounts[1]);
  await callOp(context(owner), "agent.create", { handle: "helper" });
  agent = (await database.db.select().from(schema.actor)).find(
    (row) => row.handle === "helper",
  ) as Actor;
}, 30_000);
afterAll(async () => database?.close());

it("starts a new workspace in English and a person follows it until they choose", async () => {
  expect(await workspaceLanguage(database.db)).toBe("en");
  expect(await callOp(context(member), "language.get", {})).toMatchObject({
    own: null,
    workspace: "en",
    resolved: "en",
  });
  expect(await callOp(context(member), "me", {})).toMatchObject({
    language: null,
    workspaceLanguage: "en",
  });
});

it("lets a person choose their own language and clear it again", async () => {
  const set = await callOp(context(member), "language.set", { language: "de" });
  expect(set).toMatchObject({ own: "de", resolved: "de" });
  expect(await languageOfActor(database.db, await fresh(member))).toBe("de");
  expect(await languageOfActor(database.db, await fresh(owner))).toBe("en");
  expect(await callOp(context(agent), "actor.list", { query: "toni" })).toEqual(
    [expect.objectContaining({ handle: "toni", recipientLanguage: "de" })],
  );
  expect(
    await callOp(context(agent), "search", { query: "@toni" }),
  ).toMatchObject({
    actors: [{ handle: "toni", recipientLanguage: "de" }],
  });
  const briefing = await callOp(context(agent), "prime", { names: true });
  expect(briefing).toMatchObject({
    recipientLanguage: "en",
    manual: expect.stringContaining("@owner: en"),
    names: expect.arrayContaining([
      expect.objectContaining({ ref: "@toni", recipientLanguage: "de" }),
    ]),
  });
  await callOp(context(member), "language.set", { language: null });
  expect((await callOp(context(member), "language.get", {})).own).toBeNull();
});

it("keeps the workspace default for the owner and auto away from people", async () => {
  await expect(
    callOp(context(member), "language.set", {
      language: "de",
      workspace: true,
    }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(
    callOp(context(member), "language.set", { language: "auto" }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(
    callOp(context(agent), "language.set", { language: "de" }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(context(owner), "language.set", {
    language: "de",
    workspace: true,
  });
  expect(await workspaceLanguage(database.db)).toBe("de");
  expect(await languageOfActor(database.db, await fresh(member))).toBe("de");
  await callOp(context(owner), "language.set", {
    language: "auto",
    workspace: true,
  });
  expect(await languageOfActor(database.db, await fresh(member))).toBe("en");
  await callOp(context(owner), "language.set", {
    language: "en",
    workspace: true,
  });
});

it("audits the workspace language and emits a live event that owners can undo", async () => {
  const bus = new EventBus();
  const received = vi.fn();
  const stop = bus.subscribe(received);
  try {
    const changed = await invokeOpWithEvents(
      { ...context(owner), bus },
      "language.set",
      {
        language: "de",
        workspace: true,
      },
    );
    const id = changed.events?.[0];
    if (!id) throw new Error("Missing workspace language history event");
    expect(received).toHaveBeenCalledWith(
      expect.objectContaining({
        entity: "workspace_settings",
        op: "language.set",
      }),
    );
    const history = await callOp(context(owner), "history.list", {
      entity: "workspace_settings",
    });
    expect(history).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          id: id,
          after: expect.objectContaining({ defaultLanguage: "de" }),
        }),
      ]),
    );
    await expect(
      callOp(context(member), "history.revert", { id: id }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(context(owner), "history.revert", { id: id });
    expect(await workspaceLanguage(database.db)).toBe("en");
  } finally {
    stop();
  }
});

it("uses the owner’s language for an agent in me and prime", async () => {
  await callOp(context(owner), "language.set", { language: "de" });
  try {
    expect(await callOp(context(agent), "me", {})).toMatchObject({
      workspaceLanguage: "en",
      recipientLanguage: "de",
    });
    expect(await callOp(context(agent), "prime", {})).toMatchObject({
      recipientLanguage: "de",
    });
  } finally {
    await callOp(context(owner), "language.set", { language: null });
  }
});

it("words e-mails and push notifications in the recipient's language", async () => {
  await callOp(context(member), "language.set", { language: "de" });
  expect(await languageOfEmail(database.db, "Toni@example.test")).toBe("de");
  expect(await languageOfEmail(database.db, "owner@example.test")).toBe("en");
  await callOp(context(owner), "language.set", {
    language: "auto",
    workspace: true,
  });
  expect(
    await languageOfEmail(database.db, "new@example.test", "de-DE,de;q=0.9"),
  ).toBe("de");
  await callOp(context(owner), "language.set", {
    language: "en",
    workspace: true,
  });

  await callOp(context(member), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/toni",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "phone",
  });
  send.mockResolvedValue(201);
  const [device] = await callOp(context(member), "push.list", {}).then(
    (r) => r.devices,
  );
  await callOp(context(member), "push.test", {
    id: (device as { id: string }).id,
  });
  await Promise.all(jobs.splice(0));
  const payload = JSON.parse(send.mock.calls[0]?.[1] as string);
  expect(payload.notification).toMatchObject({
    title: "Testbenachrichtigung von Zack",
    lang: "de",
  });
  await callOp(context(member), "language.set", { language: "en" });
  send.mockClear();
  await callOp(context(member), "push.test", {
    id: (device as { id: string }).id,
  });
  await Promise.all(jobs.splice(0));
  expect(
    JSON.parse(send.mock.calls[0]?.[1] as string).notification,
  ).toMatchObject({
    title: "Test notification from Zack",
    lang: "en",
  });
});

it("migrates a workspace that already has people to German", async () => {
  // The last statement of 0030: existing workspaces keep working in German.
  const sql = readFileSync(
    new URL("../src/db/migrations/0030_languages.sql", import.meta.url),
    "utf8",
  );
  const insert = sql.split("--> statement-breakpoint").at(-1) as string;
  await database.db.execute(`delete from workspace_settings`);
  expect(await workspaceLanguage(database.db)).toBe("en");
  await database.db.execute(insert);
  expect(await workspaceLanguage(database.db)).toBe("de");
});

it("words a sign-in e-mail by what the sign-in page showed, before the browser's list", () => {
  const headers = (cookie: string | null, accept: string | null) => ({
    get: (name: string) => (name === "cookie" ? cookie : accept),
  });
  expect(languageHint(headers("a=1; zack_lang=de", "en-GB,en;q=0.9"))).toBe(
    "de",
  );
  expect(languageHint(headers(null, "de-DE,de;q=0.9"))).toBe("de-DE,de;q=0.9");
  expect(languageHint(headers("zack_lang=fr", null))).toBeNull();
  expect(languageHint(undefined)).toBeNull();
});
