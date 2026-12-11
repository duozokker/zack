import { randomBytes } from "node:crypto";
import {
  type Actor,
  callOp,
  EventBus,
  type OpContext,
  provisionActor,
  schema,
} from "@zack/core";
import { waitingCards } from "@zack/core/inbox-cards";
import { createTestDb, enableTestAreas } from "@zack/core/testing";
import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { SlackConfig } from "./slack/config";
import { today, todayBlocks } from "./slack/notify";

/**
 * The test seeds an Inbox with an assigned task, a takeover linked to a task, two
 * key requests from another agent of the same person on another machine, two
 * approvals already answered, thirty drafts one agent made from meeting
 * notes, eleven withdrawn requests and four "agent connected" notes. What
 * waits on the person is four cards, first, on every surface; nothing else
 * stands between them or counts; every request link opens its own card.
 */

const origin = "https://zack.example.test";
const now = new Date();
const later = new Date(now.getTime() + 2 * 86_400_000).toISOString();
let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let mara: Actor;
let claude: Actor;
let cursor: Actor;
let notes: Actor;
const send = vi.fn<NonNullable<OpContext["push"]>["send"]>();
const jobs: Promise<void>[] = [];
const context = (actor: Actor, via: OpContext["via"] = "api"): OpContext => ({
  db: database.db,
  actor,
  via,
  now,
  origin,
  push: { publicKey: "test-key", origin, send },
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

const instruction =
  "Bestätigungslink in der Mail des Zahlungsanbieters öffnen, dann im Dashboard bestätigen";
const where = "Postfach toni@example.test, Mail „Bestätige dein Konto“";
let takeoverId: string;
let personTask: number;
let linkedTask: number;
const keyCards: string[] = [];
const keyUrls: string[] = [];
const answered: { id: string; url: string }[] = [];

beforeAll(async () => {
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  database = await createTestDb();
  const { db } = database;
  const [first, second] = await db
    .insert(schema.user)
    .values([
      { id: "toni", name: "Toni Hartwig", email: "toni@example.test" },
      { id: "mara", name: "Mara Lindqvist", email: "mara@example.test" },
    ])
    .returning();
  toni = await provisionActor(db, first);
  mara = await provisionActor(db, second);
  await enableTestAreas(db);
  claude = await agent("claude-toni", toni);
  cursor = await agent("cursor-toni", toni);
  notes = await agent("notes-toni", toni);
  await callOp(context(toni), "project.create", {
    name: "Hafenblick",
    tier: "firma",
  });

  // 1. A task a person gives Toni.
  personTask = (
    await callOp(context(mara), "task.create", {
      title: "Angebot für den Hafenblick-Workshop gegenlesen",
      assignee: toni.handle,
    })
  ).num;

  // 2. A takeover linked to the agent's own task.
  linkedTask = (
    await callOp(context(claude), "task.create", {
      title: "Live-Schlüssel beim Zahlungsanbieter anlegen und eintragen",
      confirmed: true,
    })
  ).num;
  const takeover = await callOp(context(claude, "mcp"), "request.takeover", {
    instruction,
    where,
    task: linkedTask,
    deadline: later,
  });
  takeoverId = takeover.id;
  expect(takeover.url).toBe(`${origin}/inbox?r=${takeover.id}`);

  // 3. Two key requests from another agent of Toni's on another machine.
  await callOp(context(toni), "key.create", {
    bundle: "zahlung",
    purpose: "Zahlungsanbieter",
    variables: ["LIVE_KEY", "WEBHOOK_SECRET"],
  });
  await callOp(context(toni), "key.set", {
    name: "LIVE_KEY",
    credential: "demo-live-value",
  });
  await callOp(context(toni), "key.set", {
    name: "WEBHOOK_SECRET",
    credential: "demo-webhook-value",
  });
  for (const [name, reason, minutes] of [
    ["zahlung/LIVE_KEY", "Live-Zahlungen im Shop einrichten", 30],
    ["zahlung/WEBHOOK_SECRET", "Webhook der Zahlungen prüfen", 15],
  ] as const) {
    const keys = await callOp(context(cursor, "cli"), "key.request", {
      name,
      reason,
      minutes,
      machine: "werkstatt-mac",
    });
    const card = keys.items[0].reviewId;
    if (!card) throw new Error("Missing key card");
    keyCards.push(card);
    keyUrls.push(keys.url ?? "");
    expect(keys.url).toBe(`${origin}/inbox?r=${card}`);
    expect(keys.items[0].card).toBe(keys.url);
    expect(keys.summary).toContain(
      `Send the person this link to their card: ${origin}/inbox?r=${card}`,
    );
  }

  // 4. Two approvals Toni already answered.
  for (const verdict of ["yes", "no"] as const) {
    const asked = await callOp(context(claude), "request.approval", {
      payload: {
        kind: "send-external",
        target: `Newsletter an die Liste ${verdict === "yes" ? "A" : "B"} senden`,
        values: [{ name: "liste", value: verdict === "yes" ? "A" : "B" }],
      },
      deadline: later,
    });
    await callOp(context(toni, "ui"), "request.answer", {
      id: asked.id,
      verdict,
    });
    answered.push({ id: asked.id, url: asked.url });
  }

  // 5. Thirty drafts one of Toni's agents made from meeting notes (from
  // a legacy burst larger than the current draft ceiling).
  const base = now.getTime() - 40 * 60_000;
  for (let i = 1; i <= 30; i++) {
    const at = new Date(base + i * 30_000).toISOString();
    const [task] = await db
      .insert(schema.task)
      .values({
        title: `Aus den Meeting-Notizen ${i}`,
        status: "draft",
        creatorId: notes.id,
        assigneeId: toni.id,
        updatedAt: at,
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: toni.id,
      kind: "draft",
      taskId: task.id,
      createdAt: at,
    });
  }

  // 6. Eleven withdrawn requests and four "agent connected" notes.
  for (let i = 1; i <= 11; i++) {
    const question = `Alte Frage ${i}`;
    const [row] = await db
      .insert(schema.request)
      .values({
        createdAt: new Date(now.getTime() - (2 + i) * 86_400_000).toISOString(),
        ownerId: toni.id,
        requesterId: claude.id,
        deadline: later,
        question: {
          question,
          activity: "",
          blocker: "",
          fallback: "",
          options: ["Ja", "Nein"],
          recommended: "Ja",
          reason: "",
          withdrawal: {
            actorId: claude.id,
            by: claude.handle,
            reason: "Nicht mehr nötig",
          },
        },
      })
      .returning();
    await db.insert(schema.inboxItem).values({
      actorId: toni.id,
      kind: "request",
      requestId: row.id,
      action: "withdrawn",
      title: `Zurückgezogen · ${question} · @${claude.handle}: Nicht mehr nötig`,
      createdAt: new Date(now.getTime() - i * 60_000).toISOString(),
    });
  }
  await db.insert(schema.inboxItem).values(
    Array.from({ length: 4 }, (_, i) => ({
      actorId: toni.id,
      kind: "agent_connected" as const,
      title: `@agent-${i + 1} ist verbunden`,
      createdAt: new Date(now.getTime() - i * 30_000).toISOString(),
    })),
  );
}, 60_000);

afterAll(async () => {
  vi.unstubAllEnvs();
  await Promise.all(jobs.splice(0));
  await database?.close();
});

it("puts exactly the four things that wait on Toni first, on every surface", async () => {
  // A plain call lists everything that waits, over every surface. Only the
  // exact call older installed desktop builds make, a
  // person's token over plain REST with {limit: 500}, keeps the narrow list
  // they can read (desktop-startup.test.ts).
  const legacy = await callOp(context(toni, "api"), "inbox.list", {
    limit: 500,
  });
  expect(legacy.some((row) => row.requestId)).toBe(false);
  for (const [via, input] of [
    ["mcp", {}],
    ["cli", {}],
    ["api", {}],
    ["api", { includeAllKinds: true }],
  ] as const) {
    const rows = await callOp(context(toni, via), "inbox.list", input);
    const pile = waitingCards(rows);
    expect(new Set(pile.map((card) => card.key))).toEqual(
      new Set([
        `task:${rows.find((row) => row.task === personTask)?.taskId}`,
        ...[takeoverId, ...keyCards].map((id) => `request:${id}`),
      ]),
    );
    expect(pile).toHaveLength(4);
    // Waiting cards come first in the list, before anything that is noted.
    const firstRecord = rows.findIndex((row) => row.role === "record");
    expect(
      rows.slice(0, firstRecord).every((row) => row.role === "blocker"),
    ).toBe(true);
    expect(rows.slice(firstRecord).every((row) => row.role === "record")).toBe(
      true,
    );
  }
  // The web shell's query; the apps put a person's task first, then what
  // the agents are blocked on, then the drafts (order.test.ts, requests.rs).
  const rows = await callOp(context(toni, "ui"), "inbox.list", {
    includeAllKinds: true,
  });
  // Titled by what is asked: the takeover by its instruction (the linked
  // task is the secondary line, not the title), the key requests by agent and key.
  const takeoverRow = rows.find((row) => row.requestId === takeoverId);
  expect(takeoverRow?.kind).toBe("request");
  expect(takeoverRow?.title).toBe(instruction);
  expect(takeoverRow?.task).toBe(linkedTask);
  for (const [i, card] of keyCards.entries()) {
    const title = rows.find((row) => row.requestId === card)?.title;
    expect(title).toContain(`@${cursor.handle}`);
    expect(title).toContain(
      i === 0 ? "zahlung/LIVE_KEY" : "zahlung/WEBHOOK_SECRET",
    );
  }
  const keyRequests = await callOp(context(toni, "ui"), "request.list", {
    open: true,
  });
  for (const card of keyCards) {
    const review = keyRequests.requests.find((r) => r.id === card);
    expect(review?.approval?.review?.card?.machine).toBe("werkstatt-mac");
    expect(review?.approval?.review?.card?.reason).toBeTruthy();
    expect(review?.approval?.review?.card?.minutes).toBeGreaterThan(0);
  }
  const takeover = keyRequests.requests.find((r) => r.id === takeoverId);
  expect(takeover?.taskTitle).toBe(
    "Live-Schlüssel beim Zahlungsanbieter anlegen und eintragen",
  );
  expect(takeover?.action?.where).toBe(where);

  // The thirty drafts, the withdrawn requests and the connection notes wait
  // for nobody; the answered approvals left the Inbox.
  const drafts = rows.filter((row) => row.kind === "draft");
  expect(drafts).toHaveLength(30);
  expect(drafts.every((row) => row.role === "record")).toBe(true);
  expect(rows.filter((row) => row.action === "withdrawn")).toHaveLength(11);
  expect(
    rows
      .filter(
        (row) => row.action === "withdrawn" || row.kind === "agent_connected",
      )
      .every((row) => row.role === "record"),
  ).toBe(true);
  for (const { id } of answered)
    expect(rows.some((row) => row.requestId === id)).toBe(false);

  // Every number says four: push badge (Dock and app icon), prime, Slack.
  const device = await callOp(context(toni), "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/toni",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "toni",
  });
  await Promise.all(jobs.splice(0));
  send.mockClear();
  await callOp(context(toni), "push.test", { id: device.id });
  await Promise.all(jobs.splice(0));
  const [, payload] = send.mock.calls[0];
  expect(JSON.parse(payload).notification.app_badge).toBe("4");
  const brief = await callOp(context(toni), "prime", {});
  expect(
    Object.values((brief as { inbox: Record<string, number> }).inbox).reduce(
      (sum, count) => sum + count,
      0,
    ),
  ).toBe(4);
  const data = await today({ db: database.db, bus: new EventBus() }, toni);
  const [, waiting] = todayBlocks(
    { appUrl: origin } as SlackConfig,
    data,
    "de",
  );
  const [heading, ...lines] = (
    waiting as { text: { text: string } }
  ).text.text.split("\n");
  expect(heading).toBe("*Wartet auf dich (4)*");
  expect(lines).toHaveLength(4);
  expect(lines.join("\n")).not.toContain("Meeting-Notizen");
});

it("returns one link per request that opens exactly its card", async () => {
  // Waiting, answered or withdrawn: the url names the request, and the
  // request behind it is readable by its person with that id.
  const asked = await callOp(context(claude), "request.ask", {
    activity: "Prüft den Versand",
    blocker: "Ohne Entscheidung geht es nicht weiter",
    question: "Soll der Versand heute raus?",
    options: ["Ja", "Nein"],
    recommended: "Ja",
    reason: "Der Termin hält",
    fallback: "Ich warte bis morgen",
    deadline: later,
  });
  expect(asked.url).toBe(`${origin}/inbox?r=${asked.id}`);
  for (const { id, url } of [...answered, { id: takeoverId, url: "" }]) {
    if (url) expect(url).toBe(`${origin}/inbox?r=${id}`);
    const listed = await callOp(context(toni, "ui"), "request.list", { id });
    expect(listed.requests[0]?.id).toBe(id);
    expect(listed.requests[0]?.url).toBe(`${origin}/inbox?r=${id}`);
  }
  const waited = await callOp(context(claude), "request.wait", {
    id: takeoverId,
    seconds: 0,
  });
  expect(waited.url).toBe(`${origin}/inbox?r=${takeoverId}`);
  expect(keyUrls).toEqual(keyCards.map((id) => `${origin}/inbox?r=${id}`));
});

it("releases the agent with one click on the takeover, done or not", async () => {
  const before = await callOp(context(claude), "request.wait", {
    since: 0,
    seconds: 0,
  });
  const cursorBefore = "cursor" in before ? before.cursor : 0;
  // "Done" is the card's primary button: request.answer reply Erledigt.
  await callOp(context(toni, "ui"), "request.answer", {
    id: takeoverId,
    reply: "Erledigt",
  });
  const result = await callOp(context(claude), "request.wait", {
    id: takeoverId,
    seconds: 0,
  });
  expect(result).toMatchObject({
    state: "answered",
    status: "completed",
    answer: "Erledigt",
  });
  // A listener on the agent's events (`zack wait`) wakes with the outcome.
  const events = await callOp(context(claude), "request.wait", {
    since: cursorBefore,
    seconds: 0,
  });
  expect("events" in events && events.events).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        requestId: takeoverId,
        kind: "outcome",
        outcome: expect.objectContaining({ answer: "Erledigt" }),
      }),
    ]),
  );
  // The card left the pile; the other three (and the question the link
  // test added) still wait.
  const rows = await callOp(context(toni, "mcp"), "inbox.list", {});
  const keys = waitingCards(rows).map((card) => card.key);
  expect(keys).not.toContain(`request:${takeoverId}`);
  expect(keys).toHaveLength(4);

  // "Can't do it" with a reason releases it the same way, as a refusal.
  const second = await callOp(context(claude), "request.takeover", {
    instruction: "Zwei-Faktor-Code vom Telefon eintragen",
    where: "Anmeldung beim Zahlungsanbieter",
    task: linkedTask,
    deadline: later,
  });
  await expect(
    callOp(context(toni, "ui"), "request.answer", {
      id: second.id,
      verdict: "no",
    }),
  ).rejects.toThrow(/reason/);
  await callOp(context(toni, "ui"), "request.answer", {
    id: second.id,
    verdict: "no",
    reply: "Telefon liegt im Büro",
  });
  const refused = await callOp(context(claude), "request.wait", {
    id: second.id,
    seconds: 0,
  });
  expect(refused).toMatchObject({
    state: "answered",
    status: "rejected",
    verdict: "no",
    answer: "Telefon liegt im Büro",
  });
});
