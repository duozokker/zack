import { callOp, provisionActor, schema } from "@zack/core";
import { createTestDb, enableTestAreas } from "@zack/core/testing";
import { afterAll, beforeAll, expect, it, onTestFinished, vi } from "vitest";
import { receiveSlack } from "./handlers";
import { signSlackBody, verifySlackSignature } from "./signature";

const runtime = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("../runtime.server", () => ({ getRuntime: runtime.get }));
vi.mock("./worker", () => ({ runSlackJobs: vi.fn(async () => undefined) }));

let database: Awaited<ReturnType<typeof createTestDb>>;
const key = "test-signing-key";

beforeAll(async () => {
  database = await createTestDb();
  runtime.get.mockResolvedValue(database);
  vi.stubEnv("SLACK_SIGNING_SECRET", key);
  vi.stubEnv("SLACK_BOT_TOKEN", "test-token");
  vi.stubEnv("SLACK_TEAM_ID", "T123ABC456");
  vi.stubEnv("SLACK_APP_ID", "A0PNCHHK2");
}, 30_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await database?.close();
});

function request(
  body: string,
  secret = key,
  timestamp = String(Math.floor(Date.now() / 1000)),
) {
  return new Request("http://localhost/api/slack/events", {
    method: "POST",
    body,
    headers: {
      "x-slack-request-timestamp": timestamp,
      "x-slack-signature": signSlackBody(
        secret,
        timestamp,
        new TextEncoder().encode(body),
      ),
    },
  });
}

it("verifies the raw body and rejects stale, future, wrong-secret and modified input", async () => {
  const now = Date.UTC(2026, 0, 1);
  const clock = vi.spyOn(Date, "now").mockReturnValue(now);
  onTestFinished(() => {
    clock.mockRestore();
  });

  const body = '{ "challenge": "Grüße", "type": "url_verification" }';
  expect(await (await receiveSlack(request(body), "events")).json()).toEqual({
    challenge: "Grüße",
  });
  expect(
    (await receiveSlack(request(body, "wrong secret"), "events")).status,
  ).toBe(401);
  for (const offset of [-301, 301]) {
    const stamp = String(now / 1000 + offset);
    expect(
      (await receiveSlack(request(body, key, stamp), "events")).status,
      `timestamp offset ${offset}s`,
    ).toBe(401);
  }
  expect(
    verifySlackSignature(
      request(body).headers,
      new TextEncoder().encode(`${body}\n`),
      key,
    ),
  ).toBe(false);
});

it("acknowledges concurrently replayed Slack event IDs with only one persisted invocation", async () => {
  const body = JSON.stringify({
    type: "event_callback",
    team_id: "T123ABC456",
    api_app_id: "A0PNCHHK2",
    event_id: "Ev111",
    event: {
      type: "app_mention",
      channel: "C111",
      user: "U111",
      ts: "123.456",
      text: "Bitte das Angebot prüfen",
    },
  });
  const responses = await Promise.all([
    receiveSlack(request(body), "events"),
    receiveSlack(request(body), "events"),
  ]);
  expect(responses.map((response) => response.status)).toEqual([200, 200]);
  expect(await database.db.select().from(schema.slackJob)).toMatchObject([
    { id: "T123ABC456:turn:C111:123.456" },
  ]);
});

// https://docs.slack.dev/reference/events/message.im/
const dmEvent = {
  type: "event_callback",
  team_id: "T123ABC456",
  api_app_id: "A0PNCHHK2",
  event_id: "Ev0PV52K21",
  event_time: 1355517523,
  event_context: "EC123ABC456",
  authorizations: [
    { team_id: "T123ABC456", user_id: "U2147483697", is_bot: false },
  ],
  event: {
    type: "message",
    channel: "D024BE91L",
    user: "U2147483697",
    text: "Hello from Slack",
    ts: "1355517523.000005",
    event_ts: "1355517523.000005",
    channel_type: "im",
  },
};

it("queues a reply turn for the documented Slack DM after verifying its signature", async () => {
  const body = JSON.stringify(dmEvent);
  const unsigned = request(body);
  unsigned.headers.delete("x-slack-signature");
  expect((await receiveSlack(unsigned, "events")).status).toBe(401);
  expect((await receiveSlack(request(body), "events")).status).toBe(200);
  expect(await database.db.select().from(schema.slackJob)).toContainEqual(
    expect.objectContaining({
      id: "T123ABC456:turn:D024BE91L:1355517523.000005",
      payload: expect.objectContaining({
        kind: "turn",
        channelType: "im",
        user: "U2147483697",
        text: dmEvent.event.text,
      }),
    }),
  );
});

it("acknowledges a signed event with a malformed ID", async () => {
  const body = JSON.stringify({ ...dmEvent, event_id: "Ev0:BAD" });
  expect((await receiveSlack(request(body), "events")).status).toBe(200);
});

it("exposes a skipped event with field names and a reason, without its content", async () => {
  const body = JSON.stringify({
    ...dmEvent,
    event_id: "Ev202",
    event: { type: "message", text: "PRIVATE_SENTINEL", user: "U202" },
  });
  const result = await receiveSlack(request(body), "events");
  // Read after acknowledgement, as a separate consumer would.
  const [user] = await database.db
    .insert(schema.user)
    .values({
      id: "slack-health-owner",
      email: "owner@example.test",
      emailVerified: true,
      name: "Testkonto",
    })
    .returning();
  const actor = await provisionActor(database.db, user);
  await enableTestAreas(database.db);
  const areas = await callOp(
    { db: database.db, actor, via: "mcp", now: new Date() },
    "area.list",
    {},
  );
  expect(areas.find((area) => area.id === "slack")).toMatchObject({
    slack: {
      workspace: "T123ABC456",
      lastEventAt: expect.any(String),
      lastProblem: {
        at: expect.any(String),
        request: "events",
        eventType: "message",
        reason: "message_fields",
        eventFields: ["text", "type", "user"],
      },
    },
  });
  expect(JSON.stringify(areas).includes("PRIVATE_SENTINEL")).toBe(false);
  expect(result.status).toBe(200);
});

it("acknowledges signed malformed events, interactions and commands without queuing work", async () => {
  const cases: Array<[Parameters<typeof receiveSlack>[1], string]> = [
    ["events", "{broken"],
    ["events", "null"],
    ["events", JSON.stringify({ ...dmEvent, event: [] })],
    ["events", JSON.stringify({ ...dmEvent, api_app_id: 0 })],
    ["events", "x".repeat(256_001)],
    ["interactions", new URLSearchParams({ payload: "{broken" }).toString()],
    [
      "interactions",
      new URLSearchParams({
        payload: JSON.stringify({
          type: "block_actions",
          team: { id: "T123ABC456" },
          user: { id: "U123" },
          actions: [null],
        }),
      }).toString(),
    ],
    ["commands", "command=%2Fzack&team_id=T123ABC456"],
  ];
  const pending = async () =>
    (await database.db.select().from(schema.slackJob)).filter(
      (job) => job.payload !== null,
    ).length;
  const before = await pending();
  for (const [mode, body] of cases)
    expect((await receiveSlack(request(body), mode)).status, mode).toBe(200);
  expect(await pending()).toBe(before);
  expect(
    (await receiveSlack(request(cases[4][1], "different"), "events")).status,
  ).toBe(401);
});

it("rejects a signed request for a different app even when action fields are missing", async () => {
  const command = "command=%2Fzack&team_id=T123ABC456&api_app_id=AOTHER";
  expect((await receiveSlack(request(command), "commands")).status).toBe(403);
  const interaction = new URLSearchParams({
    payload: JSON.stringify({
      type: "block_actions",
      team: { id: "T123ABC456" },
      api_app_id: "AOTHER",
    }),
  });
  expect(
    (await receiveSlack(request(interaction.toString()), "interactions"))
      .status,
  ).toBe(403);
});

it("uses the receiving workspace for a shared-channel callback", async () => {
  // https://docs.slack.dev/enterprise/developing-for-enterprise-orgs/#context-team-id
  const body = {
    ...dmEvent,
    team_id: "T061EG9R6",
    context_team_id: "T123ABC456",
    is_ext_shared_channel: true,
    event_id: "Ev0MDYHUEL",
    event: {
      ...dmEvent.event,
      type: "app_mention",
      channel: "C123ABC456",
      channel_type: "channel",
    },
  };
  expect(
    (await receiveSlack(request(JSON.stringify(body)), "events")).status,
  ).toBe(200);
  expect(
    (
      await receiveSlack(
        request(JSON.stringify({ ...body, context_team_id: body.team_id })),
        "events",
      )
    ).status,
  ).toBe(403);
  expect(await database.db.select().from(schema.slackJob)).toContainEqual(
    expect.objectContaining({
      id: "T123ABC456:turn:C123ABC456:1355517523.000005",
    }),
  );
});

it.each([
  {
    contextTeam: "T123ABC456",
    userTeam: "T9TK3CUKW",
    actionTs: "1548261231.000201",
  },
  {
    contextTeam: undefined,
    userTeam: "T123ABC456",
    actionTs: "1548261231.000202",
  },
])(
  "queues an Enterprise block action with workspace context $contextTeam",
  async ({ contextTeam, userTeam, actionTs }) => {
    // https://docs.slack.dev/reference/interaction-payloads/block_actions-payload/
    const form = new URLSearchParams({
      payload: JSON.stringify({
        type: "block_actions",
        team: null,
        context_team_id: contextTeam,
        enterprise: { id: "E123ABC456" },
        api_app_id: "A0PNCHHK2",
        user: { id: "UA8RXUSPL", team_id: userTeam },
        trigger_id: "12321423423.333649436676.d8c1bb837935619ccad0f624c448ffb3",
        container: {
          type: "message_attachment",
          message_ts: "1548261231.000200",
          channel_id: "CBR2V3XEX",
        },
        actions: [{ action_id: "zack:yes:1", action_ts: actionTs, value: "1" }],
      }),
    });
    expect(
      (await receiveSlack(request(form.toString()), "interactions")).status,
    ).toBe(200);
    expect(await database.db.select().from(schema.slackJob)).toContainEqual(
      expect.objectContaining({
        id: `T123ABC456:action:UA8RXUSPL:${actionTs}`,
      }),
    );
  },
);

it("queues a composer unfurl with Slack's opaque message reference", async () => {
  // https://docs.slack.dev/reference/events/link_shared/
  const body = JSON.stringify({
    ...dmEvent,
    event_id: "Ev123ABC456",
    event: {
      type: "link_shared",
      channel: "COMPOSER",
      user: "U123ABC456",
      message_ts:
        "U123ABC456-909b5454-75f8-4ac4-b325-1b40e230bbd8-gryl3kb80b3wm49ihzoo35fyqoq08n2y",
      source: "composer",
      links: [{ domain: "example.com", url: "https://example.com/12345" }],
    },
  });
  expect((await receiveSlack(request(body), "events")).status).toBe(200);
  expect(await database.db.select().from(schema.slackJob)).toContainEqual(
    expect.objectContaining({
      id: "T123ABC456:event:Ev123ABC456",
      payload: expect.objectContaining({ kind: "unfurl", channel: "COMPOSER" }),
    }),
  );
});

it("accepts the documented Enterprise slash command field shapes", async () => {
  // https://docs.slack.dev/interactivity/implementing-slash-commands/
  const form = new URLSearchParams({
    command: "/zack",
    text: "hilfe",
    enterprise_id: "E0001",
    team_id: "T123ABC456",
    api_app_id: "A0PNCHHK2",
    channel_id: "C0001",
    user_id: "U0001",
    trigger_id: "13345224609.738474920.8088930838d88f008e0",
  });
  expect(
    (await receiveSlack(request(form.toString()), "commands")).status,
  ).toBe(200);
  expect(await database.db.select().from(schema.slackJob)).toContainEqual(
    expect.objectContaining({
      id: "T123ABC456:command:13345224609.738474920.8088930838d88f008e0",
    }),
  );
});
