import { EventBus, FakeExtractor, provisionActor, schema } from "@zack/core";
import { createTestDb } from "@zack/core/testing";
import { and, eq, isNull } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { slackConfig } from "./config";
import { type FakeSlack, startFakeSlack } from "./fake-slack";
import { receiveSlack } from "./handlers";
import { signSlackBody } from "./signature";
import { drainSlackJobs, setSlackDeps } from "./worker";

const runtimeMock = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("../runtime.server", () => ({ getRuntime: runtimeMock.get }));

const secret = "test-signing-key";
const token = "xoxb-test";
let database: Awaited<ReturnType<typeof createTestDb>>;
let runtime: { db: typeof database.db; bus: EventBus };
let slack: FakeSlack;
let toni: Awaited<ReturnType<typeof provisionActor>>;
let jonas: Awaited<ReturnType<typeof provisionActor>>;
let counter = 0;
const extractor = new FakeExtractor({
  tasks: [
    {
      title: "Preisliste aktualisieren",
      assignee: "jonas",
      evidence: "Jonas aktualisiert die Preisliste",
      confidence: 0.9,
    },
  ],
  timeline: [],
  meeting: {
    decisions: [
      {
        text: "Neue Preise ab Januar.",
        evidence: "Jonas aktualisiert die Preisliste",
      },
    ],
    open: [],
  },
});

beforeAll(async () => {
  database = await createTestDb();
  runtime = { db: database.db, bus: new EventBus() };
  runtimeMock.get.mockResolvedValue(runtime);
  const users = await database.db
    .insert(schema.user)
    .values(
      ["toni", "jonas", "mara"].map((id) => ({
        id,
        name: id.toUpperCase(),
        email: `${id}@example.test`,
        emailVerified: true,
      })),
    )
    .returning();
  toni = await provisionActor(database.db, users[0]);
  jonas = await provisionActor(database.db, users[1]);
  await provisionActor(database.db, users[2]);
  // Meetings and Slack are areas; these tests run with both on
  // (the first owner starts with the default areas).
  for (const area of ["meetings", "slack"])
    await database.db
      .insert(schema.workspaceArea)
      .values({ area, enabled: true })
      .onConflictDoUpdate({
        target: schema.workspaceArea.area,
        set: { enabled: true },
      });
  await database.db
    .update(schema.actor)
    .set({ role: "owner" })
    .where(eq(schema.actor.id, toni.id));
  // These tests read Zack's German wording: the workspace speaks German.
  await database.db
    .insert(schema.workspaceSettings)
    .values({ defaultLanguage: "de" });
  slack = await startFakeSlack({
    token,
    team: "T1",
    users: {
      UTONI: { name: "Toni", email: "toni@example.test" },
      UJONAS: { name: "Jonas", email: "jonas@example.test" },
      UMARA: { name: "Mara", email: "mara@example.test" },
      UGAST: { name: "Gast", email: "gast@kunde.example", team: "T9" },
    },
  });
  slack.addConversation("CSALES", { name: "vertrieb" });
  vi.stubEnv("SLACK_SIGNING_SECRET", secret);
  vi.stubEnv("SLACK_BOT_TOKEN", token);
  vi.stubEnv("SLACK_API_BASE_URL", slack.url);
  vi.stubEnv("SLACK_TEAM_ID", "T1");
  setSlackDeps({ extractor });
}, 30_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  setSlackDeps(undefined);
  await slack?.close();
  await database?.close();
});

const config = () => {
  const value = slackConfig();
  if (!value) throw new Error("Slack config missing.");
  return value;
};
async function send(event: Record<string, unknown>) {
  const body = JSON.stringify({
    type: "event_callback",
    team_id: "T1",
    event_id: `EvH${++counter}`,
    authorizations: [{ is_bot: true, user_id: "UZACK" }],
    event,
  });
  const stamp = String(Math.floor(Date.now() / 1000));
  const response = await receiveSlack(
    new Request("http://localhost/api/slack/events", {
      method: "POST",
      body,
      headers: {
        "x-slack-request-timestamp": stamp,
        "x-slack-signature": signSlackBody(
          secret,
          stamp,
          new TextEncoder().encode(body),
        ),
      },
    }),
    "events",
  );
  expect(response.status).toBe(200);
  await drainSlackJobs(runtime, config());
}
async function settled(externalId: string) {
  for (let i = 0; i < 100; i++) {
    const [row] = await database.db
      .select()
      .from(schema.meeting)
      .where(eq(schema.meeting.externalId, externalId));
    if (row && row.state !== "processing" && row.state !== "waiting")
      return row;
    await new Promise((resolve) => setTimeout(resolve, 30));
  }
  throw new Error(`Meeting ${externalId} did not settle.`);
}
const now = () => Math.floor(Date.now() / 1000);
const room = (ended: boolean, extra: Record<string, unknown> = {}) => ({
  id: "R1",
  date_start: now() - 1800,
  date_end: ended ? now() - 60 : 0,
  has_ended: ended,
  created_by: "UTONI",
  participants: ended ? [] : ["UTONI"],
  participant_history: ["UTONI", "UJONAS", "UMARA"],
  ...extra,
});

it("ignores huddles until meetings are switched on for Slack", async () => {
  await send({
    type: "message",
    subtype: "huddle_thread",
    channel: "CSALES",
    ts: "1700000000.000100",
    room: room(true),
  });
  expect(await database.db.select().from(schema.meeting)).toHaveLength(0);
  await database.db.insert(schema.meetingConnection).values({
    provider: "slack",
    config: {},
    createdBy: toni.id,
  });
});

it("waits silently while the huddle runs, then reads the notes canvas when it ends", async () => {
  await send({
    type: "message",
    subtype: "huddle_thread",
    channel: "CSALES",
    ts: "1700000001.000100",
    room: room(false, { id: "R2" }),
  });
  expect(slack.called("chat.postEphemeral")).toEqual([]);

  slack.addCanvas(
    "FNOTES",
    "# Huddle-Notizen\n\n## Zusammenfassung\nJonas aktualisiert die Preisliste bis Freitag.\n",
  );
  slack.say("CSALES", "USLACKBOT", "", "1700000001.000100", {
    files: [{ id: "FNOTES", filetype: "quip", title: "Huddle-Notizen" }],
  });
  await send({
    type: "message",
    subtype: "message_changed",
    channel: "CSALES",
    message: {
      subtype: "huddle_thread",
      ts: "1700000001.000100",
      room: room(true, { id: "R2" }),
    },
  });
  const meeting = await settled("CSALES:1700000001.000100");
  expect(meeting).toMatchObject({
    state: "ready",
    title: "Huddle in #vertrieb",
    external: false,
  });
  expect(meeting.participants.map((person) => person.name)).toEqual([
    "Toni",
    "Jonas",
    "Mara",
  ]);
  expect(extractor.inputs.at(-1)?.source.text).toContain("Preisliste");
  const cards = await database.db
    .select()
    .from(schema.inboxItem)
    .where(
      and(
        eq(schema.inboxItem.meetingId, meeting.id),
        isNull(schema.inboxItem.clearedAt),
      ),
    );
  // One card, for whoever started the huddle.
  expect(cards.map((card) => card.actorId)).toEqual([toni.id]);

  // The same notes posted again into the thread change nothing.
  await send({
    type: "message",
    subtype: "file_share",
    channel: "CSALES",
    user: "UTONI",
    ts: "1700000001.000200",
    thread_ts: "1700000001.000100",
    files: [{ id: "FNOTES", filetype: "quip" }],
  });
  expect(extractor.inputs).toHaveLength(1);
});

it("asks first when a guest from another workspace took part", async () => {
  slack.addCanvas("FGUEST", "# Kundencall\nGast: Wir brauchen das Angebot.");
  await send({
    type: "message",
    subtype: "huddle_thread",
    channel: "CSALES",
    ts: "1700000002.000100",
    room: room(true, {
      id: "R3",
      participant_history: ["UTONI", "UJONAS", "UGAST"],
      attached_file_ids: ["FGUEST"],
    }),
  });
  const meeting = await settled("CSALES:1700000002.000100");
  expect(meeting).toMatchObject({ state: "asking", external: true });
  expect(
    meeting.participants.find((person) => person.name === "Gast"),
  ).toMatchObject({
    external: true,
  });
  expect(JSON.stringify(meeting.participants)).not.toContain("kunde.example");
});

it("takes the notes of a DM huddle when someone shares the canvas with Zack", async () => {
  slack.addCanvas(
    "FDM",
    "# 1:1 Toni und Mara\n![](@UMARA) übernimmt die Einarbeitung.",
  );
  await send({
    type: "message",
    channel: "DTONI",
    channel_type: "im",
    user: "UTONI",
    ts: "1700000003.000100",
    files: [{ id: "FDM", filetype: "quip" }],
  });
  const meeting = await settled("canvas:FDM");
  // The sharer's meeting: a name in the canvas text grants nothing.
  expect(meeting).toMatchObject({
    title: "1:1 Toni und Mara",
    ownerId: toni.id,
  });
  expect(meeting.participants.map((person) => person.name)).toEqual(["Toni"]);
  expect(slack.replies("DTONI").at(-1)?.text).toContain("Danke");
});

it("names a canvas without a heading in the sharer's language", async () => {
  // The workspace speaks German; Mara chose English.
  await database.db
    .update(schema.actor)
    .set({ language: "en" })
    .where(eq(schema.actor.handle, "mara"));
  for (const [file, channel, user] of [
    ["FBAREEN", "DMARA", "UMARA"],
    ["FBAREDE", "DTONI", "UTONI"],
  ] as const) {
    slack.addCanvas(file, "Nur Text, keine Überschrift.");
    await send({
      type: "message",
      channel,
      channel_type: "im",
      user,
      ts: `1700000004.00010${file === "FBAREEN" ? 1 : 2}`,
      files: [{ id: file, filetype: "quip" }],
    });
  }
  expect((await settled("canvas:FBAREEN")).title).toBe("Huddle notes");
  expect((await settled("canvas:FBAREDE")).title).toBe("Huddle-Notizen");
  await database.db
    .update(schema.actor)
    .set({ language: null })
    .where(eq(schema.actor.handle, "mara"));
});

it("gives a channel huddle to whoever started it", async () => {
  slack.addCanvas("FPART", "# Notizen\nToni: Budget besprochen.");
  await send({
    type: "message",
    subtype: "huddle_thread",
    channel: "CSALES",
    ts: "1700000006.000100",
    room: room(true, {
      id: "R6",
      created_by: "UJONAS",
      participant_history: ["UTONI", "UJONAS", "UMARA", "UGONE"],
      attached_file_ids: ["FPART"],
    }),
  });
  const meeting = await settled("CSALES:1700000006.000100");
  expect(meeting.ownerId).toBe(jonas.id);
});

it("names a huddle in a private channel without the channel's name", async () => {
  slack.addConversation("CPRIV", {
    name: "geschaeftsfuehrung",
    is_private: true,
  });
  slack.addCanvas("FPRIV", "# Notizen\nToni: Umbau besprochen.");
  await send({
    type: "message",
    subtype: "huddle_thread",
    channel: "CPRIV",
    ts: "1700000007.000100",
    room: room(true, { id: "R7", attached_file_ids: ["FPRIV"] }),
  });
  const meeting = await settled("CPRIV:1700000007.000100");
  expect(meeting).toMatchObject({ title: "Huddle", ownerId: toni.id });
});

it("does not import a channel huddle's canvas twice when someone else shares it in a DM", async () => {
  const before = await database.db.select().from(schema.meeting);
  const replies = slack.replies("DJONAS").length;
  await send({
    type: "message",
    channel: "DJONAS",
    channel_type: "im",
    user: "UJONAS",
    ts: "1700000008.000100",
    files: [{ id: "FNOTES", filetype: "quip" }],
  });
  const after = await database.db.select().from(schema.meeting);
  // No write to the other person's row.
  expect(after).toEqual(before);
  // Someone else's meeting: the same reply as for a new one, nothing more.
  expect(slack.replies("DJONAS").length).toBe(replies + 1);
  expect(slack.replies("DJONAS").at(-1)?.text).toContain("Danke");
});

it("reports a missing scope on the Meetings page instead of failing silently", async () => {
  slack.addCanvas("FSCOPE", "# Notizen\nToni: kurz.");
  slack.errorOnce("canvases.getContent", "missing_scope");
  await send({
    type: "message",
    subtype: "huddle_thread",
    channel: "CSALES",
    ts: "1700000004.000100",
    room: room(true, { id: "R5", attached_file_ids: ["FSCOPE"] }),
  });
  const [connection] = await database.db
    .select()
    .from(schema.meetingConnection);
  expect(connection.problem).toMatch(/canvases:read/);
});

it("reads no canvas and says nothing while the Meetings area is off", async () => {
  const set = (enabled: boolean) =>
    database.db
      .update(schema.workspaceArea)
      .set({ enabled })
      .where(eq(schema.workspaceArea.area, "meetings"));
  await set(false);
  try {
    slack.addCanvas("FOFF", "# Aus\nToni: Nichts davon.");
    const canvases = slack.called("canvases.getContent").length;
    const hints = slack.called("chat.postEphemeral").length;
    const messages = slack.called("chat.postMessage").length;
    await send({
      type: "message",
      subtype: "huddle_thread",
      channel: "CSALES",
      ts: "1700000099.000100",
      room: room(false, { id: "ROFF" }),
    });
    await send({
      type: "message",
      channel: "DTONI",
      channel_type: "im",
      user: "UTONI",
      ts: "1700000099.000200",
      files: [{ id: "FOFF", filetype: "quip" }],
    });
    expect(slack.called("canvases.getContent").length).toBe(canvases);
    expect(slack.called("chat.postEphemeral").length).toBe(hints);
    // Not even the "switched off" answer to a DM.
    expect(slack.called("chat.postMessage").length).toBe(messages);
  } finally {
    await set(true);
  }
});
