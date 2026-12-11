import { randomBytes } from "node:crypto";
import {
  callOp,
  EventBus,
  FakeExtractor,
  provisionActor,
  schema,
} from "@zack/core";
import {
  type AgentModelReply,
  type AuthorizedWrite,
  authorizedWrite,
  createAction,
  FakeAgentModel,
  unresolvedMention,
} from "@zack/core/agent";
import { createTestDb, enableTestAreas } from "@zack/core/testing";
import { and, eq, sql } from "drizzle-orm";
import {
  afterAll,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from "vitest";
import { handleAction, renderCard } from "./actions";
import { cardBlocks, cardLanguage, retryBlocks } from "./blocks";
import type { Block } from "./client";
import { slackConfig } from "./config";
import { runTurn } from "./conversation";
import { type FakeSlack, startFakeSlack } from "./fake-slack";
import { receiveSlack } from "./handlers";
import { languageOfSlackUser, slackLanguage } from "./identity";
import { scanNotifications } from "./notify";
import { RetryLater } from "./outbox";
import { signSlackBody } from "./signature";
import { drainSlackJobs, setSlackDeps } from "./worker";

const runtimeMock = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("../runtime.server", () => ({ getRuntime: runtimeMock.get }));

const secret = "test-signing-key";
const token = "xoxb-test";
let database: Awaited<ReturnType<typeof createTestDb>>;
let runtime: { db: typeof database.db; bus: EventBus };
let slack: FakeSlack;
let model: FakeAgentModel;
let classifyReply: (
  reply: string,
) => AgentModelReply | Promise<AgentModelReply>;
let script: (
  call: number,
  request: string,
) => AgentModelReply | Promise<AgentModelReply>;
/** What the authoriser reads from the person's message in a test. */
let authorize: (request: string) => AuthorizedWrite[];
/** Every request the authoriser was shown. */
let asked: string[] = [];
let lea: Awaited<ReturnType<typeof provisionActor>>;
let jonas: Awaited<ReturnType<typeof provisionActor>>;
let eventCounter = 0;

const text = (value: string): AgentModelReply => ({
  content: [{ type: "text", text: value, citations: null }],
  stopReason: "end_turn",
});
const tool = (
  name: string,
  input: Record<string, unknown>,
): AgentModelReply => ({
  content: [
    {
      type: "tool_use",
      id: `toolu_${Math.random().toString(36).slice(2)}`,
      name,
      input,
      caller: { type: "direct" },
    },
  ],
  stopReason: "tool_use",
});

beforeAll(async () => {
  database = await createTestDb();
  runtime = { db: database.db, bus: new EventBus() };
  runtimeMock.get.mockResolvedValue(runtime);
  const users = await database.db
    .insert(schema.user)
    .values([
      {
        id: "lea",
        name: "Lea Sommer",
        email: "lea@example.test",
        emailVerified: true,
      },
      {
        id: "jonas",
        name: "Jonas Weber",
        email: "jonas@example.test",
        emailVerified: true,
      },
      {
        id: "unv",
        name: "Unverified",
        email: "unv@example.test",
        emailVerified: false,
      },
    ])
    .returning();
  lea = await provisionActor(database.db, users[0]);
  await enableTestAreas(database.db);
  // These tests read Zack's German Slack wording: the workspace speaks German.
  await callOp(
    { db: database.db, actor: lea, via: "ui", now: new Date() },
    "language.set",
    { language: "de", workspace: true },
  );
  jonas = await provisionActor(database.db, users[1]);
  await provisionActor(database.db, users[2]);
  slack = await startFakeSlack({
    token,
    team: "T1",
    users: {
      ULEA: { name: "Lea Sommer", email: "lea@example.test" },
      UTONI: { name: "Toni Hartwig", email: "toni@example.test" },
      UJONAS: { name: "Jonas Weber", email: "jonas@example.test" },
      UMAL: { name: "Mallory", email: "mallory@evil.test" },
      UUNV: { name: "Unverified", email: "unv@example.test" },
    },
  });
  vi.stubEnv("SLACK_SIGNING_SECRET", secret);
  vi.stubEnv("SLACK_BOT_TOKEN", token);
  vi.stubEnv("SLACK_API_BASE_URL", slack.url);
  vi.stubEnv("BETTER_AUTH_URL", "https://zack.example.test");
  vi.stubEnv("SLACK_TEAM_ID", "T1");
}, 30_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await slack?.close();
  await database?.close();
});
beforeEach(() => {
  script = () => text("Fertig.");
  authorize = () => [];
  asked = [];
  model = new FakeAgentModel((request, call) => {
    const last = JSON.stringify(request.messages.at(-1));
    return script(call, last);
  });
  classifyReply = (reply) =>
    text(
      JSON.stringify({
        kind:
          reply === "2" || reply === "Which credential do you mean"
            ? "follow_up"
            : "answer",
      }),
    );
  setSlackDeps({
    model: {
      respond(request, signal) {
        if (!request.outputFormat) return model.respond(request, signal);
        expect(request.tools).toEqual([]);
        const content = request.messages[0]?.content;
        if (typeof content !== "string")
          throw new Error("Missing classification data");
        const data = JSON.parse(
          content.slice("<data>".length, -"</data>".length),
        );
        return Promise.resolve(classifyReply(data.reply));
      },
    },
    authorizer: {
      async authorize({ request }) {
        asked.push(request);
        return { writes: authorize(request) };
      },
    },
    extractor: new FakeExtractor({
      tasks: [
        {
          title: "Vertrag an Müller schicken",
          evidence: "Schick den Vertrag an Müller.",
        },
      ],
      timeline: [],
    }),
  });
});

const config = () => {
  const value = slackConfig();
  if (!value) throw new Error("Slack config missing.");
  return value;
};
const drain = () => drainSlackJobs(runtime, config());

function signed(
  path: string,
  body: string,
  headers: Record<string, string> = {},
) {
  const stamp = String(Math.floor(Date.now() / 1000));
  return new Request(`http://localhost/api/slack/${path}`, {
    method: "POST",
    body,
    headers: {
      "x-slack-request-timestamp": stamp,
      "x-slack-signature": signSlackBody(
        secret,
        stamp,
        new TextEncoder().encode(body),
      ),
      ...headers,
    },
  });
}
function event(payload: Record<string, unknown>, id = `Ev${++eventCounter}`) {
  return JSON.stringify({
    type: "event_callback",
    team_id: "T1",
    event_id: id,
    authorizations: [{ is_bot: true, user_id: "UZACK" }],
    event: payload,
  });
}
async function send(
  payload: Record<string, unknown>,
  headers?: Record<string, string>,
) {
  const response = await receiveSlack(
    signed("events", event(payload), headers),
    "events",
  );
  expect(response.status).toBe(200);
  await drain();
}
async function click(
  user: string,
  value: string,
  yes = true,
  message?: { channel: string; ts: string; blocks?: unknown[] },
  choice?: { block: string; selections: string[] },
) {
  const body = new URLSearchParams({
    payload: JSON.stringify({
      type: "block_actions",
      team: { id: "T1" },
      user: { id: user },
      trigger_id: `trig.${Math.random()}`,
      container: message
        ? {
            type: "message",
            channel_id: message.channel,
            message_ts: message.ts,
          }
        : { type: "message" },
      message: message ? { blocks: message.blocks } : undefined,
      ...(choice
        ? {
            state: {
              values: {
                [choice.block]: {
                  "zack:choices": {
                    selected_options: choice.selections.map((value) => ({
                      value,
                    })),
                  },
                },
              },
            },
          }
        : {}),
      actions: [
        {
          block_id: choice?.block,
          action_id: choice
            ? "zack:submit-choices"
            : yes
              ? "zack:yes"
              : "zack:no",
          value,
          action_ts: String(Date.now() + Math.random()),
        },
      ],
    }),
  });
  const response = await receiveSlack(
    signed("interactions", body.toString()),
    "interactions",
  );
  expect(response.status).toBe(200);
  await drain();
}
/** Values of every button in the given blocks. */
function buttons(blocks: unknown[] | undefined) {
  return (blocks ?? []).flatMap((block) =>
    (
      (block as { elements?: { value?: string; text?: { text: string } }[] })
        .elements ?? []
    )
      .filter((element) => element.value)
      .map((element) => ({
        value: element.value as string,
        label: element.text?.text,
      })),
  );
}
const finalReplies = (channel: string, thread: string) =>
  slack.replies(channel, thread).filter((message) => !message.streaming);

describe("identity", () => {
  it("answers unmapped and unverified Slack users only with a private hint", async () => {
    const before = model.requests.length;
    for (const user of ["UMAL", "UUNV"]) {
      const ts = slack.say("C1", user, "<@UZACK> was ist offen?");
      await send({
        type: "app_mention",
        user,
        channel: "C1",
        ts,
        text: "<@UZACK> was ist offen?",
      });
    }
    const hints = slack.called("chat.postEphemeral");
    expect(hints.map((call) => call.args.user)).toEqual(["UMAL", "UUNV"]);
    expect(String(hints[0].args.text)).toContain("keinem aktiven Zack-Konto");
    expect(model.requests.length).toBe(before);
    expect(slack.replies("C1")).toEqual([]);
    const areas = await callOp(
      { db: database.db, actor: lea, via: "mcp", now: new Date() },
      "area.list",
      {},
    );
    expect(
      areas.find((area) => area.id === "slack")?.slack?.lastProblem,
    ).toMatchObject({
      request: "events",
      eventType: "app_mention",
      reason: "unmapped_user",
    });
  });
});

describe("conversations", () => {
  it("acknowledges, streams one task line per tool call and posts the answer exactly once", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "list", mine: true })
        : text("Nichts offen.");
    const ts = slack.say("C2", "ULEA", "<@UZACK> was ist offen für mich?");
    const mention = {
      type: "app_mention",
      user: "ULEA",
      channel: "C2",
      ts,
      text: "<@UZACK> was ist offen für mich?",
    };
    // Slack retries and the twin message event must not start a second turn.
    await send(mention);
    await send(mention, {
      "x-slack-retry-num": "1",
      "x-slack-retry-reason": "http_timeout",
    });
    await send({ ...mention, type: "message", channel_type: "channel" });
    expect(
      slack
        .called("agents.sessions.setStatus")
        .some((call) => call.args.status === "processing"),
    ).toBe(true);
    const replies = slack.replies("C2", ts);
    expect(replies).toHaveLength(1);
    expect(replies[0].streaming).toBe(false);
    expect(replies[0].chunks).toBeUndefined();
    expect(replies[0].text).toBe("Nichts offen.");
    expect(replies[0].blocks).toEqual([
      { type: "markdown", text: "Nichts offen." },
    ]);
    const chunks = slack.calls
      .filter(
        (call) =>
          ["chat.startStream", "chat.appendStream", "chat.stopStream"].includes(
            call.method,
          ) &&
          (call.args.thread_ts === ts || call.args.ts === replies[0].ts),
      )
      .flatMap((call) => call.args.chunks);
    expect(chunks).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          type: "task_update",
          title: "Lese Aufgaben",
          status: "in_progress",
        }),
        expect.objectContaining({ type: "task_update", status: "complete" }),
        { type: "markdown_text", text: "Nichts offen." },
      ]),
    );
    expect(slack.called("chat.startStream")[0].args).toMatchObject({
      recipient_user_id: "ULEA",
      recipient_team_id: "T1",
    });
    expect(model.requests.length).toBe(2);
  });

  it("gives short questions a plain reply and continues the thread without a new mention", async () => {
    script = (call) =>
      text(call === 0 ? "Hallo Lea." : "Ja, immer noch nichts.");
    const ts = slack.say("C3", "ULEA", "<@UZACK> hallo");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C3",
      ts,
      text: "<@UZACK> hallo",
    });
    expect(finalReplies("C3", ts).map((message) => message.text)).toEqual([
      "Hallo Lea.",
    ]);
    expect(
      slack
        .called("chat.startStream")
        .filter((call) => call.args.channel === "C3"),
    ).toEqual([]);
    const follow = slack.say("C3", "UJONAS", "und jetzt?", ts);
    await send({
      type: "message",
      channel_type: "channel",
      user: "UJONAS",
      channel: "C3",
      ts: follow,
      thread_ts: ts,
      text: "und jetzt?",
    });
    expect(finalReplies("C3", ts).map((message) => message.text)).toEqual([
      "Hallo Lea.",
      "Ja, immer noch nichts.",
    ]);
    const second = JSON.stringify(model.requests.at(-1)?.messages);
    expect(second).toContain("hallo");
    expect(second).toContain("Hallo Lea.");
    expect(second).toContain("@jonas");
    // A reply in a thread Zack never joined stays private between people.
    const other = slack.say("C3", "ULEA", "nur unter uns");
    const reply = slack.say("C3", "UJONAS", "ok", other);
    const count = model.requests.length;
    await send({
      type: "message",
      channel_type: "channel",
      user: "UJONAS",
      channel: "C3",
      ts: reply,
      thread_ts: other,
      text: "ok",
    });
    expect(model.requests.length).toBe(count);
  });
});

describe("explicit, inferred and confirmed", () => {
  it("turns a thread into drafts with buttons and approves one click once", async () => {
    const root = slack.say("C4", "UJONAS", "Schick den Vertrag an Müller.");
    const ts = slack.say("C4", "ULEA", "<@UZACK> mach daraus Aufgaben", root);
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Ein Entwurf, siehe unten.");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C4",
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const [answer] = finalReplies("C4", root);
    const [task] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.title, "Vertrag an Müller schicken"));
    expect(task.status).toBe("draft");
    const [approve] = buttons(answer.blocks);
    expect(approve.label).toBe("Übernehmen");
    const message = { channel: "C4", ts: answer.ts, blocks: answer.blocks };
    await click("UJONAS", approve.value, true, message);
    await click("UJONAS", approve.value, true, message);
    const [approved] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.id, task.id));
    expect(approved.status).toBe("todo");
    const approvals = await database.db
      .select()
      .from(schema.event)
      .where(eq(schema.event.op, "task.approve"));
    expect(approvals.filter((row) => row.entityId === task.id)).toHaveLength(1);
    expect(approvals.find((row) => row.entityId === task.id)).toMatchObject({
      actorId: jonas.id,
      via: "slack",
    });
    const updated = slack.called("chat.update").at(-1);
    expect(JSON.stringify(updated?.args.blocks)).toContain("<@UJONAS>");
  });

  it("carries out an explicit instruction for the person and notifies the assignee by DM", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", {
            action: "create",
            title: "Angebot für Müller prüfen",
            assignee: "jonas",
          })
        : text("Angelegt.");
    authorize = (request) =>
      request === "Leg eine Aufgabe für Jonas an: Angebot für Müller prüfen"
        ? [
            authorizedWrite("task.create", {
              title: "Angebot für Müller prüfen",
              assignee: "Jonas",
            }),
          ]
        : [];
    const ts = slack.say(
      "DLEA",
      "ULEA",
      "Leg eine Aufgabe für Jonas an: Angebot für Müller prüfen",
    );
    await send({
      type: "message",
      channel_type: "im",
      user: "ULEA",
      channel: "DLEA",
      ts,
      text: "Leg eine Aufgabe für Jonas an: Angebot für Müller prüfen",
    });
    const [task] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.title, "Angebot für Müller prüfen"));
    expect(task).toMatchObject({
      status: "todo",
      creatorId: lea.id,
      assigneeId: jonas.id,
    });
    const [created] = await database.db
      .select()
      .from(schema.event)
      .where(eq(schema.event.entityId, task.id));
    expect(created).toMatchObject({ actorId: lea.id, via: "slack" });
    const [answer] = finalReplies("DLEA", ts);
    expect(buttons(answer.blocks).map((button) => button.label)).toEqual([
      "Rückgängig",
    ]);

    await scanNotifications(runtime);
    await drain();
    const dm = slack.replies("UJONAS");
    expect(dm).toHaveLength(1);
    expect(dm[0].text).toContain("Neu für dich von @lea");
    const [start, giveBack] = buttons(dm[0].blocks);
    expect([start.label, giveBack.label]).toEqual(["Starten", "Zurückgeben"]);
    // Only the recipient can use their buttons.
    await click("ULEA", start.value, true, {
      channel: "DJONAS",
      ts: dm[0].ts,
      blocks: dm[0].blocks,
    });
    expect(
      (
        await database.db
          .select()
          .from(schema.task)
          .where(eq(schema.task.id, task.id))
      )[0].status,
    ).toBe("todo");
    await click("UJONAS", start.value, true, {
      channel: "DJONAS",
      ts: dm[0].ts,
      blocks: dm[0].blocks,
    });
    expect(
      (
        await database.db
          .select()
          .from(schema.task)
          .where(eq(schema.task.id, task.id))
      )[0].status,
    ).toBe("doing");
    const items = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.taskId, task.id));
    expect(items.every((item) => item.clearedAt)).toBe(true);
    // A second scan never sends the same notification again.
    await scanNotifications(runtime);
    await drain();
    expect(slack.replies("UJONAS")).toHaveLength(1);
  });

  it("sends an agent's request for a person but not its own record", async () => {
    const now = new Date();
    const agentOf = async (owner: typeof jonas, handle: string) => {
      const made = await callOp(
        { db: database.db, actor: owner, via: "ui", now },
        "agent.create",
        { handle },
      );
      const helper = await database.db.query.actor.findFirst({
        where: eq(schema.actor.id, made.id),
      });
      if (!helper) throw new Error("Missing agent.");
      return { db: database.db, actor: helper, via: "api" as const, now };
    };
    const as = await agentOf(jonas, "record-slack");
    const before = slack.replies("UJONAS").length;
    const record = await callOp(as, "task.create", {
      title: "Notiz: Cache leeren",
    });
    // A draft Jonas's own agent proposes to Jonas is noted, not sent
    // (inbox-cards.ts ownAgentDraft); one from Lea's agent asks Jonas.
    const proposal = await callOp(as, "task.create", {
      title: "Vorschlag: Cache täglich leeren",
      assignee: jonas.handle,
    });
    const other = await agentOf(lea, "request-slack");
    const blocker = await callOp(other, "task.create", {
      title: "Bitte Zugang zum Shop freigeben",
      assignee: jonas.handle,
    });
    await scanNotifications(runtime);
    await drain();
    const sent = slack.replies("UJONAS").slice(before);
    expect(sent).toHaveLength(1);
    expect(sent[0].text).toContain(`Z-${blocker.num}`);
    expect(sent[0].text).not.toContain(`Z-${record.num}`);
    expect(sent[0].text).not.toContain(`Z-${proposal.num}`);
  });

  it("asks before trashing and lets only the requester confirm", async () => {
    const task = await callOp(
      { db: database.db, actor: lea, via: "ui", now: new Date() },
      "task.create",
      { title: "Alte Idee" },
    );
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "status", id: task.num, status: "trash" })
        : text("Bitte bestätigen.");
    const ts = slack.say("C5", "ULEA", `<@UZACK> wirf Z-${task.num} weg`);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C5",
      ts,
      text: `<@UZACK> wirf Z-${task.num} weg`,
    });
    const [answer] = finalReplies("C5", ts);
    const [confirm] = buttons(answer.blocks);
    expect(confirm.label).toBe("Bestätigen");
    const message = { channel: "C5", ts: answer.ts, blocks: answer.blocks };
    await click("UJONAS", confirm.value, true, message);
    expect(
      (
        await database.db
          .select()
          .from(schema.task)
          .where(eq(schema.task.id, task.id))
      )[0].status,
    ).toBe("todo");
    expect(
      String(slack.called("chat.postEphemeral").at(-1)?.args.text),
    ).toContain("nur die Person");
    await click("ULEA", confirm.value, true, message);
    expect(
      (
        await database.db
          .select()
          .from(schema.task)
          .where(eq(schema.task.id, task.id))
      )[0].status,
    ).toBe("trash");
  });
});

describe("reliability", () => {
  it("backs off on 429 and still posts once", async () => {
    script = () => text("Kurz und gut.");
    slack.failOnce("chat.postMessage", 429, 1);
    const ts = slack.say("C6", "ULEA", "<@UZACK> kurz?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C6",
      ts,
      text: "<@UZACK> kurz?",
    });
    expect(finalReplies("C6", ts)).toEqual([]);
    const [job] = await database.db
      .select()
      .from(schema.slackJob)
      .where(eq(schema.slackJob.id, `T1:turn:C6:${ts}`));
    expect(job.payload).not.toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 1_100));
    await drain();
    expect(finalReplies("C6", ts).map((message) => message.text)).toEqual([
      "Kurz und gut.",
    ]);
    expect(model.requests.length).toBe(1);
  });

  it("resumes after a crash mid-answer without repeating the write or the stream", async () => {
    let crashed = false;
    script = (call) => {
      if (call === 0)
        return tool("zack_task", {
          action: "create",
          title: "Nur einmal anlegen",
        });
      if (!crashed) {
        crashed = true;
        throw new Error("process died");
      }
      return text("Angelegt.");
    };
    const ts = slack.say("DLEA", "ULEA", "Leg Nur einmal anlegen an");
    await send({
      type: "message",
      channel_type: "im",
      user: "ULEA",
      channel: "DLEA",
      ts,
      text: "Leg Nur einmal anlegen an",
    });
    await database.db
      .update(schema.slackJob)
      .set({ availableAt: new Date().toISOString() })
      .where(eq(schema.slackJob.id, `T1:turn:DLEA:${ts}`));
    await drain();
    const tasks = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.title, "Nur einmal anlegen"));
    expect(tasks).toHaveLength(1);
    const replies = slack.replies("DLEA", ts);
    expect(replies).toHaveLength(1);
    expect(replies[0]).toMatchObject({ streaming: false, text: "Angelegt." });
    expect(
      slack
        .called("chat.startStream")
        .filter((call) => call.args.thread_ts === ts),
    ).toHaveLength(1);
  });

  it("fails visibly with a retry button that resumes the turn", async () => {
    let healthy = false;
    script = () => {
      if (!healthy) throw new Error("model down");
      return text("Jetzt klappt es.");
    };
    const ts = slack.say("C7", "ULEA", "<@UZACK> geht das?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C7",
      ts,
      text: "<@UZACK> geht das?",
    });
    const id = `T1:turn:C7:${ts}`;
    for (let attempt = 0; attempt < 4; attempt++) {
      await database.db
        .update(schema.slackJob)
        .set({ availableAt: new Date().toISOString() })
        .where(eq(schema.slackJob.id, id));
      await drain();
    }
    const health = async () =>
      (
        await callOp(
          { db: database.db, actor: lea, via: "mcp", now: new Date() },
          "area.list",
          {},
        )
      ).find((area) => area.id === "slack")?.slack;
    const beforeRetry = await health();
    expect(beforeRetry?.lastProblem?.reason).toBe("processing_failed");
    const [failure] = finalReplies("C7", ts);
    expect(failure.text).toBe("Das hat nicht geklappt.");
    const [retry] = buttons(failure.blocks);
    healthy = true;
    const retryAs = (user: string, stamp: string) =>
      new URLSearchParams({
        payload: JSON.stringify({
          type: "block_actions",
          team: { id: "T1" },
          user: { id: user },
          container: {
            type: "message",
            channel_id: "C7",
            message_ts: failure.ts,
          },
          message: { blocks: failure.blocks },
          actions: [
            { action_id: "zack:retry", value: retry.value, action_ts: stamp },
          ],
        }),
      }).toString();
    // Someone else cannot resume Lea's turn.
    await receiveSlack(
      signed("interactions", retryAs("UJONAS", "1.0")),
      "interactions",
    );
    await drain();
    expect(
      String(slack.called("chat.postEphemeral").at(-1)?.args.text),
    ).toContain("nur die Person neu starten");
    expect(finalReplies("C7", ts).map((message) => message.text)).toEqual([
      "Das hat nicht geklappt.",
    ]);
    const body = new URLSearchParams({
      payload: JSON.stringify({
        type: "block_actions",
        team: { id: "T1" },
        user: { id: "ULEA" },
        container: {
          type: "message",
          channel_id: "C7",
          message_ts: failure.ts,
        },
        message: { blocks: failure.blocks },
        actions: [
          { action_id: "zack:retry", value: retry.value, action_ts: "1.1" },
        ],
      }),
    });
    await receiveSlack(signed("interactions", body.toString()), "interactions");
    await drain();
    expect(finalReplies("C7", ts).map((message) => message.text)).toEqual([
      "Neuer Versuch läuft.",
      "Jetzt klappt es.",
    ]);
    const recovered = await health();
    expect(recovered?.lastProblem).toEqual(beforeRetry?.lastProblem);
    expect(
      (recovered?.lastReplyAt ?? "") > (beforeRetry?.lastReplyAt ?? ""),
    ).toBe(true);
  });

  it("stops a running turn from the stop control", async () => {
    script = async (call) => {
      if (call === 0) {
        await receiveSlack(
          signed(
            "events",
            event({
              type: "agent_session_stopped",
              channel: "C8",
              thread_ts: stopTs,
              user: "ULEA",
            }),
          ),
          "events",
        );
        return tool("zack_task", { action: "create", title: "Nie angelegt" });
      }
      return text("unerwartet");
    };
    const stopTs = slack.say("C8", "ULEA", "<@UZACK> leg Nie angelegt an");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C8",
      ts: stopTs,
      text: "<@UZACK> leg Nie angelegt an",
    });
    expect(
      await database.db
        .select()
        .from(schema.task)
        .where(eq(schema.task.title, "Nie angelegt")),
    ).toEqual([]);
    expect(finalReplies("C8", stopTs).map((message) => message.text)).toEqual([
      "Angehalten.",
    ]);
  });

  it("lets only the requester stop a turn", async () => {
    script = async (call) => {
      if (call === 0) {
        for (const user of ["UJONAS", "UMAL"])
          await receiveSlack(
            signed(
              "events",
              event({
                type: "agent_session_stopped",
                channel: "C9",
                thread_ts: root,
                user,
              }),
            ),
            "events",
          );
        return tool("zack_task", { action: "list", mine: true });
      }
      return text("Läuft weiter.");
    };
    const root = slack.say("C9", "ULEA", "<@UZACK> was ist offen?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C9",
      ts: root,
      text: "<@UZACK> was ist offen?",
    });
    expect(finalReplies("C9", root).map((message) => message.text)).toEqual([
      "Läuft weiter.",
    ]);
  });

  it("opens the task modal only for mapped people", async () => {
    const opened = slack.called("views.open").length;
    const body = new URLSearchParams({
      payload: JSON.stringify({
        type: "message_action",
        callback_id: "zack_task",
        team: { id: "T1" },
        user: { id: "UMAL" },
        channel: { id: "C10" },
        message: { text: "Bitte Rechnung prüfen", ts: "1.000001" },
        trigger_id: "trig.mal",
      }),
    });
    const response = await receiveSlack(
      signed("interactions", body.toString()),
      "interactions",
    );
    expect(response.status).toBe(200);
    expect(slack.called("views.open")).toHaveLength(opened);
    expect(slack.called("chat.postEphemeral").at(-1)?.args).toMatchObject({
      user: "UMAL",
      text: expect.stringContaining("keinem aktiven Zack-Konto"),
    });
  });

  it("starts no second stream when an earlier one may exist, and answers as a message", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "list", mine: true })
        : text("Antwort als Nachricht.");
    const ts = slack.say("C11", "ULEA", "<@UZACK> was ist offen?");
    // An earlier run claimed the stream and died before hearing back.
    await database.db
      .insert(schema.slackPost)
      .values({ key: `stream:C11:${ts}:0`, channel: "C11" });
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C11",
      ts,
      text: "<@UZACK> was ist offen?",
    });
    expect(
      slack
        .called("chat.startStream")
        .filter((call) => call.args.channel === "C11"),
    ).toEqual([]);
    const replies = finalReplies("C11", ts);
    expect(replies.map((message) => message.text)).toEqual([
      "Antwort als Nachricht.",
    ]);
    expect(replies[0].metadata?.event_payload?.key).toBe(`answer:C11:${ts}`);
  });

  it("creates the modal's task and its source link together, once", async () => {
    const submit = () =>
      receiveSlack(
        signed(
          "interactions",
          new URLSearchParams({
            payload: JSON.stringify({
              type: "view_submission",
              team: { id: "T2" },
              user: { id: "ULEA" },
              view: {
                id: "V1",
                app_installed_team_id: "T1",
                callback_id: "zack_task_modal",
                private_metadata: JSON.stringify({
                  channel: "C12",
                  ts: "1700000000.000100",
                }),
                state: {
                  values: {
                    title: { v: { value: "Messestand buchen" } },
                    body: { v: { value: "Für März." } },
                  },
                },
              },
            }),
          }).toString(),
        ),
        "interactions",
      );
    await submit();
    await submit();
    await drain();
    const tasks = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.title, "Messestand buchen"));
    expect(tasks).toHaveLength(1);
    const comments = await database.db
      .select()
      .from(schema.comment)
      .where(eq(schema.comment.taskId, tasks[0].id));
    expect(comments.map((comment) => comment.body)).toEqual([
      expect.stringContaining(
        "Aus Slack: https://slack.example.test/archives/C12/",
      ),
    ]);
    const [job] = await database.db
      .select()
      .from(schema.slackJob)
      .where(eq(schema.slackJob.id, "T1:submit:V1"));
    expect(job.taskNum).toBe(tasks[0].num);
  });

  it("recovers a DM notification in the DM channel instead of posting it again", async () => {
    const task = await callOp(
      { db: database.db, actor: lea, via: "ui", now: new Date() },
      "task.create",
      { title: "Notiz zustellen", assignee: "jonas" },
    );
    const [item] = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.taskId, task.id));
    const key = `notify:${item.id}`;
    // The post went out, then the process died before storing its ts.
    await database.db
      .insert(schema.slackPost)
      .values({ key, channel: "DJONAS" });
    const posted = slack.say("DJONAS", "UZACK", "Neu für dich", undefined, {
      bot_id: "BZACK",
      metadata: { event_type: "zack_post", event_payload: { key } },
    });
    const before = slack.replies("UJONAS").length;
    await scanNotifications(runtime);
    await drain();
    expect(slack.replies("UJONAS")).toHaveLength(before);
    const [row] = await database.db
      .select()
      .from(schema.slackPost)
      .where(eq(schema.slackPost.key, key));
    expect(row.ts).toBe(posted);
  });
});

describe("Slack message delivery and stored results", () => {
  it("shows the authoriser mentions as Zack handles, never Slack names", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "create", title: "Plakat drucken" })
        : text("Ok.");
    const message =
      "<@UZACK> leg für <@UJONAS> und <@UMAL|Lea Sommer> an: Plakat drucken";
    const ts = slack.say("C20", "ULEA", message);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C20",
      ts,
      text: message,
    });
    expect(asked).toEqual([
      `leg für @jonas und ${unresolvedMention} an: Plakat drucken`,
    ]);
  });

  it("treats a stream that already shows the final answer as delivered", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "list", mine: true })
        : text("Endgültige Antwort.");
    // Slack applies the stop, the worker never hears back.
    slack.loseReplyOnce("chat.stopStream");
    const ts = slack.say("C21", "ULEA", "<@UZACK> was ist offen?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C21",
      ts,
      text: "<@UZACK> was ist offen?",
    });
    await database.db
      .update(schema.slackJob)
      .set({ availableAt: new Date().toISOString() })
      .where(eq(schema.slackJob.id, `T1:turn:C21:${ts}`));
    await drain();
    const replies = slack.replies("C21", ts);
    expect(replies.map((reply) => reply.text)).toEqual(["Endgültige Antwort."]);
    const [job] = await database.db
      .select()
      .from(schema.slackJob)
      .where(eq(schema.slackJob.id, `T1:turn:C21:${ts}`));
    expect(job.payload).toBeNull();
  });

  it("shows the recorded outcome when the card update failed after the click", async () => {
    const task = await callOp(
      { db: database.db, actor: lea, via: "ui", now: new Date() },
      "task.create",
      { title: "Alte Liste" },
    );
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "status", id: task.num, status: "trash" })
        : text("Bitte bestätigen.");
    const ts = slack.say("C22", "ULEA", `<@UZACK> wirf Z-${task.num} weg`);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C22",
      ts,
      text: `<@UZACK> wirf Z-${task.num} weg`,
    });
    const [answer] = finalReplies("C22", ts);
    const [confirm] = buttons(answer.blocks);
    slack.failOnce("chat.update", 500, 1);
    const updates = slack.called("chat.update").length;
    await click("ULEA", confirm.value, true, {
      channel: "C22",
      ts: answer.ts,
      blocks: answer.blocks,
    });
    expect(slack.called("chat.update")).toHaveLength(updates + 1);
    await database.db
      .update(schema.slackJob)
      .set({ availableAt: new Date().toISOString() })
      .where(sql`${schema.slackJob.payload} is not null`);
    await new Promise((resolve) => setTimeout(resolve, 1_100));
    await drain();
    const last = slack.called("chat.update").at(-1);
    expect(slack.called("chat.update")).toHaveLength(updates + 2);
    expect(JSON.stringify(last?.args.blocks)).toContain("✓");
    expect(JSON.stringify(last?.args.blocks)).toContain("<@ULEA>");
  });

  it("opens the complete stored value and approves from there", async () => {
    const bodyMd = `# Reiseregeln\n\n  Eingerückt bleibt eingerückt.\n${"Lang ".repeat(80)}`;
    script = (call) =>
      call === 0
        ? tool("zack_doc", {
            action: "create",
            slug: "reiseregeln",
            title: "Reiseregeln",
            bodyMd,
          })
        : text("Bitte bestätigen.");
    const ts = slack.say("C23", "ULEA", "<@UZACK> leg die Wiki-Seite an");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C23",
      ts,
      text: "<@UZACK> leg die Wiki-Seite an",
    });
    const [answer] = finalReplies("C23", ts);
    // Clipped: no approval on the card itself, only after seeing it all.
    expect(buttons(answer.blocks).map((b) => b.label)).toEqual([
      "Ganz ansehen",
      "Abbrechen",
    ]);
    const view = buttons(answer.blocks).find((b) => b.label === "Ganz ansehen");
    if (!view) throw new Error("expected Ganz ansehen");
    const body = (user: string) =>
      new URLSearchParams({
        payload: JSON.stringify({
          type: "block_actions",
          team: { id: "T1" },
          user: { id: user },
          trigger_id: `trig.view.${user}`,
          container: {
            type: "message",
            channel_id: "C23",
            message_ts: answer.ts,
          },
          message: { blocks: answer.blocks, thread_ts: ts },
          actions: [
            { action_id: "zack:view", value: view.value, action_ts: "9.9" },
          ],
        }),
      }).toString();
    // Someone else sees nothing.
    const opened = slack.called("views.open").length;
    await receiveSlack(signed("interactions", body("UJONAS")), "interactions");
    expect(slack.called("views.open")).toHaveLength(opened);
    await receiveSlack(signed("interactions", body("ULEA")), "interactions");
    const modal = slack.called("views.open").at(-1)?.args.view as {
      blocks: unknown[];
      private_metadata: string;
      submit?: unknown;
    };
    const shown = JSON.stringify(modal.blocks);
    expect(shown).toContain(JSON.stringify(bodyMd).slice(1, -1));
    expect(modal.submit).toBeDefined();
    // The label carries values too: never read as mrkdwn.
    expect((modal.blocks[0] as { text: { type: string } }).text.type).toBe(
      "plain_text",
    );
    await receiveSlack(
      signed(
        "interactions",
        new URLSearchParams({
          payload: JSON.stringify({
            type: "view_submission",
            team: { id: "T1" },
            user: { id: "ULEA" },
            view: {
              id: "VVIEW1",
              callback_id: "zack_action_view",
              private_metadata: modal.private_metadata,
            },
          }),
        }).toString(),
      ),
      "interactions",
    );
    await drain();
    const [doc] = await database.db
      .select()
      .from(schema.doc)
      .where(eq(schema.doc.slug, "reiseregeln"));
    expect(doc.bodyMd).toBe(bodyMd);
    const last = slack.called("chat.update").at(-1);
    expect(JSON.stringify(last?.args.blocks)).toContain("✓");
  });

  it("imports a shared German huddle transcript with each speaker's text intact", async () => {
    slack.addFile(
      "FHUDDLE",
      "WEBVTT\n\n00:00:00.000 --> 00:00:04.000\n<v Stimme Ä>Prüfen wir die Übergänge?\n\n" +
        "00:00:04.000 --> 00:00:07.000\n<v Stimme Ö>Ja, dafür brauchen wir zwölf Würfel.\n",
      { filetype: "vtt", mimetype: "text/vtt", title: "Testhuddle" },
    );
    const file = { id: "FHUDDLE" };
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "FHUDDLE" })
        : text("Entwurf erstellt.");
    setSlackDeps({
      model,
      extractor: new FakeExtractor({
        tasks: [
          { title: "Übergänge prüfen", evidence: "Prüfen wir die Übergänge?" },
        ],
        timeline: [],
      }),
    });
    const channel = "DHUDDLE";
    const message = "Bitte das Huddle auswerten.";
    const ts = slack.say(channel, "ULEA", message, undefined, {
      files: [file],
    });
    await send({
      type: "message",
      subtype: "file_share",
      channel,
      user: "ULEA",
      ts,
      text: message,
      files: [file],
    });
    const [source] = await database.db
      .select()
      .from(schema.source)
      .where(eq(schema.source.title, "Testhuddle"));
    expect(source?.kind).toBe("transcript");
    expect(
      Boolean(
        source?.text ===
          "Stimme Ä: Prüfen wir die Übergänge?\nStimme Ö: Ja, dafür brauchen wir zwölf Würfel.",
      ),
    ).toBe(true);
    const drafts = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.sourceId, source.id));
    expect(drafts.some((task) => task.status === "draft")).toBe(true);
  });

  it("delivers late extraction results once through a durable job", async () => {
    const as = { ...runtime, actor: lea, via: "api", now: new Date() } as const;
    const project = { slug: "zeitleiste", name: "P", tier: "firma" } as const;
    await callOp(as, "project.create", project);
    // Lea reads English; the stored timeline label stays as main stored it.
    await callOp(as, "language.set", { language: "en" });
    onTestFinished(async () => {
      await callOp(as, "language.set", { language: null });
    });
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    setSlackDeps({
      model,
      extractionWait: 100,
      extractor: {
        async extract() {
          await gate;
          return {
            tasks: [
              { title: "Saal mieten", evidence: "Bitte den Saal mieten." },
            ],
            timeline: [
              {
                title: "Saal gebucht",
                kind: "slack",
                evidence: "Bitte den Saal mieten.",
                project: "zeitleiste",
              },
            ],
          };
        },
      },
    });
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Läuft noch.");
    const root = slack.say("C24", "UJONAS", "Bitte den Saal mieten.");
    const ts = slack.say("C24", "ULEA", "<@UZACK> mach daraus Aufgaben", root);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C24",
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const late = await database.db
      .select()
      .from(schema.slackJob)
      .where(sql`${schema.slackJob.id} like 'T1:extracted:%'`);
    expect(late).toHaveLength(1);
    release();
    for (let i = 0; i < 40; i++) {
      const [task] = await database.db
        .select()
        .from(schema.task)
        .where(eq(schema.task.title, "Saal mieten"));
      if (task) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    for (let round = 0; round < 2; round++) {
      await database.db
        .update(schema.slackJob)
        .set({ availableAt: new Date().toISOString() })
        .where(eq(schema.slackJob.id, late[0].id));
      await drain();
    }
    const done = finalReplies("C24", root).filter(
      (reply) => reply.text === "The analysis is done.",
    );
    expect(done).toHaveLength(1);
    expect(buttons(done[0].blocks).map((b) => b.label)).toContain("Accept");
    const [timeline] = await database.db
      .select()
      .from(schema.agentAction)
      .where(eq(schema.agentAction.op, "timeline.add"));
    expect(timeline.label).toBe("Timeline: Saal gebucht");
  });
});

/** A click on any button of a posted message, without draining the jobs. */
async function press(
  user: string,
  actionId: string,
  value: string,
  message: { channel: string; ts: string; blocks?: unknown[] },
) {
  const response = await receiveSlack(
    signed(
      "interactions",
      new URLSearchParams({
        payload: JSON.stringify({
          type: "block_actions",
          team: { id: "T1" },
          user: { id: user },
          container: {
            type: "message",
            channel_id: message.channel,
            message_ts: message.ts,
          },
          message: { blocks: message.blocks },
          actions: [
            {
              action_id: actionId,
              value,
              action_ts: String(Date.now() + Math.random()),
            },
          ],
        }),
      }).toString(),
    ),
    "interactions",
  );
  expect(response.status).toBe(200);
}
const due = (id: string) =>
  database.db
    .update(schema.slackJob)
    .set({ availableAt: new Date().toISOString() })
    .where(eq(schema.slackJob.id, id));
const actionIds = (blocks: unknown[]) =>
  blocks.flatMap((block) =>
    ((block as { elements?: { action_id?: string }[] }).elements ?? []).flatMap(
      (element) => (element.action_id ? [element.action_id] : []),
    ),
  );

describe("Slack turn and action recovery", () => {
  it("retries an inconclusive read instead of posting the answer twice", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "list", mine: true })
        : text("Nur einmal, bitte.");
    slack.loseReplyOnce("chat.stopStream");
    // The recovery read fails once: that says nothing about delivery.
    slack.failOnce("conversations.replies", 500);
    const ts = slack.say("C31", "ULEA", "<@UZACK> was ist offen?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C31",
      ts,
      text: "<@UZACK> was ist offen?",
    });
    for (let round = 0; round < 2; round++) {
      await due(`T1:turn:C31:${ts}`);
      await drain();
    }
    expect(slack.replies("C31", ts).map((reply) => reply.text)).toEqual([
      "Nur einmal, bitte.",
    ]);
  });

  it("counts a stream as delivered only by its own marker, not by matching text", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "list", mine: true })
        : text("Antwort ohne Marker.");
    slack.failOnce("chat.stopStream", 500);
    const ts = slack.say("C32", "ULEA", "<@UZACK> was ist offen?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C32",
      ts,
      text: "<@UZACK> was ist offen?",
    });
    // The stream ended some other way and happens to show the same words.
    const [stream] = slack.replies("C32", ts);
    stream.streaming = false;
    stream.text = "Antwort ohne Marker.";
    await due(`T1:turn:C32:${ts}`);
    await drain();
    const replies = finalReplies("C32", ts);
    expect(replies).toHaveLength(2);
    expect(replies[1].metadata?.event_payload?.key).toBe(`answer:C32:${ts}`);
  });

  it("approves only where everything it writes is visible", () => {
    const card = {
      kind: "action" as const,
      mode: "confirm" as const,
      action: "00000000-0000-4000-8000-000000000001",
      label: "Wiki-Seite regeln schreiben",
    };
    const ids = (more: Record<string, unknown>) =>
      actionIds(cardBlocks([{ ...card, ...more }], config(), "de"));
    expect(ids({ detail: "Ziel: Z-1" })).toEqual(["zack:yes", "zack:no"]);
    expect(ids({ detail: "Inhalt: …", full: true })).toEqual([
      "zack:view",
      "zack:no",
    ]);
    // Cut by the card itself, though no value was flagged.
    expect(ids({ detail: `Inhalt: ${"x".repeat(4_000)}` })).toEqual([
      "zack:view",
      "zack:no",
    ]);
    // Too large even for the full view: only Zack itself.
    expect(
      ids({
        detail: "Inhalt: …",
        full: true,
        large: true,
        target: "doc:regeln",
      }),
    ).toEqual(["zack:link", "zack:no"]);
  });

  it("renders a retried click from the stored outcomes of every action on the card", async () => {
    const asLea = {
      db: database.db,
      actor: lea,
      via: "ui" as const,
      now: new Date(),
    };
    const first = await callOp(asLea, "task.create", { title: "Karte A" });
    const second = await callOp(asLea, "task.create", { title: "Karte B" });
    script = (call) =>
      call === 0
        ? tool("zack_task", {
            action: "status",
            id: first.num,
            status: "doing",
          })
        : call === 1
          ? tool("zack_task", {
              action: "status",
              id: second.num,
              status: "doing",
            })
          : text("Bitte bestätigen.");
    const said = `<@UZACK> kümmer dich um Z-${first.num} und Z-${second.num}`;
    const ts = slack.say("C33", "ULEA", said);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C33",
      ts,
      text: said,
    });
    const [answer] = finalReplies("C33", ts);
    const [yesA, , yesB] = buttons(answer.blocks);
    const message = { channel: "C33", ts: answer.ts, blocks: answer.blocks };
    await click("ULEA", yesB.value, true, message);
    // A retried click of A still carries the original card.
    await click("ULEA", yesA.value, true, message);
    const last = slack.called("chat.update").at(-1)?.args.blocks as unknown[];
    expect(buttons(last)).toEqual([]);
    expect(JSON.stringify(last).match(/✓/g)).toHaveLength(2);
  });

  it("words a decided card's outcome in the card's language, whoever clicks and whatever they chose since", async () => {
    const asLea = {
      db: database.db,
      actor: lea,
      via: "ui" as const,
      now: new Date(),
    };
    const setLanguage = (language: string | null) =>
      database.db
        .update(schema.actor)
        .set({ language })
        .where(eq(schema.actor.id, lea.id));
    const item = await callOp(asLea, "task.create", { title: "Karte EN" });
    // Lea reads English when the card is posted, German when it is decided.
    await setLanguage("en");
    // Each card proposes to start a task and asks to confirm it.
    const card = async (num: number) => {
      script = (call) =>
        call % 2 === 0
          ? tool("zack_task", { action: "status", id: num, status: "doing" })
          : text("Please confirm.");
      const said = `<@UZACK> kümmer dich um Z-${num}`;
      const ts = slack.say("C34", "ULEA", said);
      await send({
        type: "app_mention",
        user: "ULEA",
        channel: "C34",
        ts,
        text: said,
      });
      return finalReplies("C34", ts)[0];
    };
    const answer = await card(item.num);
    const [yes, no] = buttons(answer.blocks);
    expect(yes.label).toBe("Run");
    const shown = (
      (answer.blocks as { block_id?: string }[]).find((block) =>
        String(block.block_id).startsWith("txt:"),
      ) as unknown as {
        elements: { elements: { text: string; style?: unknown }[] }[];
      }
    ).elements[0].elements.find((part) => !part.style)?.text;
    await setLanguage("de");
    await click("ULEA", no.value, false, {
      channel: "C34",
      ts: answer.ts,
      blocks: answer.blocks,
    });
    const update = slack.called("chat.update").at(-1)?.args;
    const outcome = JSON.stringify(update?.blocks);
    expect(outcome).toContain(`✗ ${shown} declined · `);
    expect(update?.text).toMatch(/^✗ .+ declined · /);
    expect(outcome).not.toContain("abgelehnt");

    // A stale action keeps the card's English wording and stores the
    // result in the current actor language.
    const moved = await callOp(asLea, "task.create", { title: "Karte EN 2" });
    await setLanguage("en");
    const stale = await card(moved.num);
    const [run] = buttons(stale.blocks);
    await callOp(asLea, "task.status", { id: moved.num, status: "review" });
    await setLanguage("de");
    await click("ULEA", run.value, true, {
      channel: "C34",
      ts: stale.ts,
      blocks: stale.blocks,
    });
    expect(slack.called("chat.update").at(-1)?.args.text).toBe(
      `⚠ Z-${moved.num} has changed in the meantime. Check it in Zack.`,
    );
    const [kept] = await database.db
      .select()
      .from(schema.agentAction)
      .where(eq(schema.agentAction.id, run.value));
    expect(kept.result).toBe(
      `Z-${moved.num} hat sich inzwischen geändert. Bitte in Zack ansehen.`,
    );
    await setLanguage(null);
  });

  it("binds the retry button to the attempt that failed", async () => {
    const id = "T1:turn:C34:1700000000.000001";
    const base = {
      kind: "turn",
      team: "T1",
      channel: "C34",
      channelType: "channel",
      user: "ULEA",
      ts: "1700000000.000001",
      root: "1700000000.000001",
      text: "<@UZACK> hallo",
    };
    await database.db
      .insert(schema.slackJob)
      .values({ id, payload: null, state: { payload: { ...base, retry: 1 } } });
    const blocks = [...retryBlocks(id, 0, "de"), ...retryBlocks(id, 1, "de")];
    const ts = slack.say("C34", "UZACK", "Das hat nicht geklappt.", undefined, {
      bot_id: "BZACK",
      blocks,
    });
    const message = { channel: "C34", ts, blocks };
    await press("ULEA", "zack:retry", `${id}#0`, message);
    await drain();
    const [job] = await database.db
      .select()
      .from(schema.slackJob)
      .where(eq(schema.slackJob.id, id));
    expect(job.payload).toBeNull();
    expect(slack.called("chat.update").at(-1)?.args.text).toBe(
      "Dieser Versuch ist überholt.",
    );
    script = () => text("Hallo.");
    await press("ULEA", "zack:retry", `${id}#1`, message);
    await drain();
    expect(slack.called("chat.update").at(-1)?.args.text).toBe(
      "Neuer Versuch läuft.",
    );
  });

  it("offers the requester a retry for a failed extraction, keyed to the source", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let runs = 0;
    setSlackDeps({
      model,
      extractionWait: 100,
      extractor: {
        async extract() {
          if (runs++ === 0) {
            await gate;
            throw new Error("Modell nicht erreichbar.");
          }
          return {
            tasks: [
              { title: "Bühne bauen", evidence: "Bitte die Bühne bauen." },
            ],
            timeline: [],
          };
        },
      },
    });
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Läuft noch.");
    const root = slack.say("C35", "UJONAS", "Bitte die Bühne bauen.");
    const ts = slack.say("C35", "ULEA", "<@UZACK> mach daraus Aufgaben", root);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C35",
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const [late] = await database.db
      .select()
      .from(schema.slackJob)
      .where(
        sql`${schema.slackJob.id} like 'T1:extracted:%' and ${schema.slackJob.payload}->>'channel' = 'C35'`,
      );
    release();
    const sourceId = String((late.payload as { sourceId: string }).sourceId);
    const status = async () =>
      (
        await database.db
          .select({ status: schema.source.status })
          .from(schema.source)
          .where(eq(schema.source.id, sourceId))
      )[0].status;
    for (let i = 0; i < 40 && (await status()) === "processing"; i++)
      await new Promise((resolve) => setTimeout(resolve, 50));
    await due(late.id);
    await drain();
    const [failed] = finalReplies("C35", root).filter(
      (reply) => reply.text === "Die Auswertung ist fehlgeschlagen.",
    );
    const [retry] = buttons(failed.blocks);
    const message = { channel: "C35", ts: failed.ts, blocks: failed.blocks };
    await press("UJONAS", "zack:source", retry.value, message);
    await drain();
    expect(await status()).toBe("failed");
    await press("ULEA", "zack:source", retry.value, message);
    await drain();
    for (let i = 0; i < 40 && (await status()) === "processing"; i++)
      await new Promise((resolve) => setTimeout(resolve, 50));
    await due(late.id);
    await drain();
    const done = finalReplies("C35", root).filter(
      (reply) => reply.text === "Die Auswertung ist fertig.",
    );
    expect(done).toHaveLength(1);
    expect(buttons(done[0].blocks).map((b) => b.label)).toContain("Übernehmen");
  });

  it("tells the thread when late results could not be delivered, with a retry", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    setSlackDeps({
      model,
      extractionWait: 100,
      extractor: {
        async extract() {
          await gate;
          return {
            tasks: [
              { title: "Licht testen", evidence: "Bitte das Licht testen." },
            ],
            timeline: [],
          };
        },
      },
    });
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Läuft noch.");
    const root = slack.say("C36", "UJONAS", "Bitte das Licht testen.");
    const ts = slack.say("C36", "ULEA", "<@UZACK> mach daraus Aufgaben", root);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C36",
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const [late] = await database.db
      .select()
      .from(schema.slackJob)
      .where(
        sql`${schema.slackJob.id} like 'T1:extracted:%' and ${schema.slackJob.payload}->>'channel' = 'C36'`,
      );
    release();
    for (let i = 0; i < 40; i++) {
      const [task] = await database.db
        .select()
        .from(schema.task)
        .where(eq(schema.task.title, "Licht testen"));
      if (task) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    for (let attempt = 0; attempt < 4; attempt++) {
      slack.failOnce("chat.postMessage", 500);
      // The notice itself first meets a rate limit: it waits, it is not lost.
      if (attempt === 3) slack.failOnce("chat.postMessage", 429, 1);
      await due(late.id);
      await drain();
    }
    await due(late.id);
    await drain();
    const [lost] = finalReplies("C36", root).filter(
      (reply) => reply.text === "Die Entwürfe konnte ich nicht zustellen.",
    );
    const [retry] = buttons(lost.blocks);
    await press("ULEA", "zack:source", retry.value, {
      channel: "C36",
      ts: lost.ts,
      blocks: lost.blocks,
    });
    await drain();
    const done = finalReplies("C36", root).filter(
      (reply) => reply.text === "Die Auswertung ist fertig.",
    );
    expect(done).toHaveLength(1);
    expect(buttons(done[0].blocks).map((b) => b.label)).toContain("Übernehmen");
  });
});

describe("Slack retries and concurrent card updates", () => {
  it("does not post an answer again after a manual retry when the stream delivered it", async () => {
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "list", mine: true })
        : text("Schon zugestellt.");
    // Slack applies the final stop, but every recovery read of this attempt fails.
    slack.loseReplyOnce("chat.stopStream");
    for (let i = 0; i < 3; i++) slack.failOnce("conversations.replies", 500);
    const ts = slack.say("C41", "ULEA", "<@UZACK> was ist offen?");
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C41",
      ts,
      text: "<@UZACK> was ist offen?",
    });
    for (let attempt = 0; attempt < 4; attempt++) {
      await due(`T1:turn:C41:${ts}`);
      await drain();
    }
    const failure = finalReplies("C41", ts).find(
      (reply) => reply.text === "Das hat nicht geklappt.",
    );
    if (!failure) throw new Error("expected the failure notice");
    const [retry] = buttons(failure.blocks);
    await press("ULEA", "zack:retry", retry.value, {
      channel: "C41",
      ts: failure.ts,
      blocks: failure.blocks,
    });
    await drain();
    expect(
      finalReplies("C41", ts).filter((reply) =>
        reply.text?.includes("Schon zugestellt."),
      ),
    ).toHaveLength(1);
  });

  it("shows stored values literally, never as mrkdwn", () => {
    const blocks = cardBlocks(
      [
        {
          kind: "action",
          mode: "confirm",
          action: "00000000-0000-4000-8000-000000000002",
          label: "Wiki-Seite *regeln* schreiben",
          detail: "Inhalt: *Pflicht* und _kursiv_",
        },
        {
          kind: "draft",
          num: 7,
          title: "*Fett* bestellen",
          action: "00000000-0000-4000-8000-000000000003",
        },
      ],
      config(),
      "de",
    );
    const mrkdwn: string[] = [];
    const walk = (value: unknown) => {
      if (Array.isArray(value)) value.forEach(walk);
      else if (value && typeof value === "object") {
        const node = value as Record<string, unknown>;
        if (node.type === "mrkdwn") mrkdwn.push(String(node.text));
        Object.values(node).forEach(walk);
      }
    };
    walk(blocks);
    expect(mrkdwn.join(" ")).not.toMatch(/Pflicht|regeln|Fett/);
    const json = JSON.stringify(blocks);
    expect(json).toContain('"text":"Inhalt: *Pflicht* und _kursiv_"');
    expect(json).toContain('"text":" *Fett* bestellen"');
  });

  it("measures a hanging extraction from the current attempt, not the upload", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    setSlackDeps({
      model,
      extractionWait: 100,
      extractor: {
        async extract() {
          await gate;
          return {
            tasks: [{ title: "Ton prüfen", evidence: "Bitte den Ton prüfen." }],
            timeline: [],
          };
        },
      },
    });
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Läuft noch.");
    const root = slack.say("C42", "UJONAS", "Bitte den Ton prüfen.");
    const ts = slack.say("C42", "ULEA", "<@UZACK> mach daraus Aufgaben", root);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C42",
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const [late] = await database.db
      .select()
      .from(schema.slackJob)
      .where(
        sql`${schema.slackJob.id} like 'T1:extracted:%' and ${schema.slackJob.payload}->>'channel' = 'C42'`,
      );
    const sourceId = String((late.payload as { sourceId: string }).sourceId);
    // Uploaded long ago (a retried source); the current attempt just started.
    await database.db
      .update(schema.source)
      .set({ createdAt: new Date(Date.now() - 2 * 3_600_000).toISOString() })
      .where(eq(schema.source.id, sourceId));
    await due(late.id);
    await drain();
    expect(finalReplies("C42", root).map((reply) => reply.text)).not.toContain(
      "Die Auswertung hängt. Bitte in Zack nachsehen.",
    );
    release();
    for (let i = 0; i < 40; i++) {
      const [task] = await database.db
        .select()
        .from(schema.task)
        .where(eq(schema.task.title, "Ton prüfen"));
      if (task) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    await due(late.id);
    await drain();
    expect(finalReplies("C42", root).map((reply) => reply.text)).toContain(
      "Die Auswertung ist fertig.",
    );
  });

  it("keeps the card right when two clicks on it overlap", async () => {
    const asLea = {
      db: database.db,
      actor: lea,
      via: "ui" as const,
      now: new Date(),
    };
    const first = await callOp(asLea, "task.create", { title: "Overlap A" });
    const second = await callOp(asLea, "task.create", { title: "Overlap B" });
    script = (call) =>
      call === 0
        ? tool("zack_task", {
            action: "status",
            id: first.num,
            status: "doing",
          })
        : call === 1
          ? tool("zack_task", {
              action: "status",
              id: second.num,
              status: "doing",
            })
          : text("Bitte bestätigen.");
    const said = `<@UZACK> kümmer dich um Z-${first.num} und Z-${second.num}`;
    const ts = slack.say("C43", "ULEA", said);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C43",
      ts,
      text: said,
    });
    const [answer] = finalReplies("C43", ts);
    const [yesA, , yesB] = buttons(answer.blocks);
    const job = (id: string) => ({
      id,
      availableAt: new Date().toISOString(),
      createdAt: new Date().toISOString(),
      payload: null,
      taskNum: null,
      attempts: 1,
      state: null,
    });
    const payload = (value: string) => ({
      kind: "action",
      team: "T1",
      user: "ULEA",
      actionId: "zack:yes",
      value,
      channel: "C43",
      messageTs: answer.ts,
      blocks: answer.blocks,
    });
    // A's card update is slow: B is decided and rendered meanwhile.
    slack.stallOnce("chat.update", 800);
    const clickA = handleAction(
      runtime,
      config(),
      job("overlap-a"),
      payload(yesA.value),
    );
    await new Promise((resolve) => setTimeout(resolve, 300));
    await handleAction(
      runtime,
      config(),
      job("overlap-b"),
      payload(yesB.value),
    );
    await clickA;
    const card = slack
      .messages("C43")
      .find((message) => message.ts === answer.ts);
    expect(buttons(card?.blocks)).toEqual([]);
  });

  it("reports an extraction that fails before the answer, with a retry", async () => {
    setSlackDeps({
      model,
      extractionWait: 3_000,
      extractor: {
        async extract() {
          throw new Error("Modell nicht erreichbar.");
        },
      },
    });
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Hat nicht geklappt.");
    const root = slack.say("C44", "UJONAS", "Bitte die Kasse zählen.");
    const ts = slack.say("C44", "ULEA", "<@UZACK> mach daraus Aufgaben", root);
    await send({
      type: "app_mention",
      user: "ULEA",
      channel: "C44",
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const [failed] = finalReplies("C44", root).filter(
      (reply) => reply.text === "Die Auswertung ist fehlgeschlagen.",
    );
    expect(buttons(failed?.blocks).map((b) => b.label)).toEqual([
      "Nochmal versuchen",
    ]);
  });
});

describe("Recovering Slack card and notice delivery", () => {
  /** A request whose extraction finishes late, in its own thread. */
  async function lateResults(channel: string, title: string) {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    setSlackDeps({
      model,
      extractionWait: 100,
      extractor: {
        async extract() {
          await gate;
          return {
            tasks: [{ title, evidence: `Bitte ${title}.` }],
            timeline: [],
          };
        },
      },
    });
    script = (call) =>
      call === 0
        ? tool("zack_extract", { attachment: "thread" })
        : text("Läuft noch.");
    const root = slack.say(channel, "UJONAS", `Bitte ${title}.`);
    const ts = slack.say(
      channel,
      "ULEA",
      "<@UZACK> mach daraus Aufgaben",
      root,
    );
    await send({
      type: "app_mention",
      user: "ULEA",
      channel,
      ts,
      thread_ts: root,
      text: "<@UZACK> mach daraus Aufgaben",
    });
    const [late] = await database.db
      .select()
      .from(schema.slackJob)
      .where(
        sql`${schema.slackJob.id} like 'T1:extracted:%' and ${schema.slackJob.payload}->>'channel' = ${channel}`,
      );
    release();
    for (let i = 0; i < 40; i++) {
      const [task] = await database.db
        .select()
        .from(schema.task)
        .where(eq(schema.task.title, title));
      if (task) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return { root, late };
  }
  const lost = (channel: string, root: string) =>
    finalReplies(channel, root).filter(
      (reply) => reply.text === "Die Entwürfe konnte ich nicht zustellen.",
    );

  it("does not post the cards again when a retry follows a delivery Slack did apply", async () => {
    const { root, late } = await lateResults("C51", "Kabel prüfen");
    // Slack posts the cards but answers 500; every later look into the thread fails.
    slack.loseReplyOnce("chat.postMessage");
    for (let attempt = 0; attempt < 4; attempt++) {
      if (attempt) slack.failOnce("conversations.replies", 500);
      await due(late.id);
      await drain();
    }
    await due(late.id);
    await drain();
    const [notice] = lost("C51", root);
    const [retry] = buttons(notice.blocks);
    await press("ULEA", "zack:source", retry.value, {
      channel: "C51",
      ts: notice.ts,
      blocks: notice.blocks,
    });
    await drain();
    expect(
      finalReplies("C51", root).filter(
        (reply) => reply.text === "Die Auswertung ist fertig.",
      ),
    ).toHaveLength(1);
  });

  it("keeps the notice queued when Slack also refuses it four times", async () => {
    const { root, late } = await lateResults("C52", "Pult prüfen");
    for (let attempt = 0; attempt < 7; attempt++) {
      slack.failOnce("chat.postMessage", 500);
      // The fourth failed delivery turns into the notice, tried in the same run.
      if (attempt === 3) slack.failOnce("chat.postMessage", 500);
      await due(late.id);
      await drain();
    }
    expect(lost("C52", root)).toHaveLength(0);
    await due(late.id);
    await drain();
    expect(lost("C52", root)).toHaveLength(1);
  });
});

describe("integration review", () => {
  const dm = async (channel: string, message: string) => {
    const ts = slack.say(channel, "ULEA", message);
    await send({
      type: "message",
      channel_type: "im",
      user: "ULEA",
      channel,
      ts,
      text: message,
    });
  };

  it("names no task by the label of a link that leads elsewhere", async () => {
    const task = await callOp(
      { db: database.db, actor: lea, via: "ui", now: new Date() },
      "task.create",
      { title: "Hinter dem Etikett" },
    );
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "status", id: task.num, status: "done" })
        : text("Fertig.");
    authorize = () => [
      authorizedWrite("task.status", { task: task.num, status: "done" }),
    ];
    await dm("DLEA", `Setz <https://example.org/a|Z-${task.num}> auf erledigt`);
    expect(asked.at(-1)).toBe("Setz https://example.org/a auf erledigt");
    const [after] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.id, task.id));
    expect(after.status).toBe("todo");
  });

  it("still reads this instance's own labelled link when text touches it, and keeps typed spacing", async () => {
    const task = await callOp(
      { db: database.db, actor: lea, via: "ui", now: new Date() },
      "task.create",
      { title: "Eigener Link mit Strich" },
    );
    script = (call) =>
      call === 0
        ? tool("zack_task", { action: "status", id: task.num, status: "done" })
        : text("Fertig.");
    authorize = () => [
      authorizedWrite("task.status", { task: task.num, status: "done" }),
    ];
    await dm(
      "DLEA",
      `Setz <https://zack.example.test/?t=${task.num}|Z-${task.num}>—erledigt.    Danke`,
    );
    expect(asked.at(-1)).toBe(
      `Setz https://zack.example.test/?t=${task.num} —erledigt.    Danke`,
    );
    const [after] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.id, task.id));
    expect(after.status).toBe("done");
  });

  it("keeps a mention a mention when it is glued to a word", async () => {
    const task = await callOp(
      { db: database.db, actor: lea, via: "ui", now: new Date() },
      "task.create",
      { title: "Geklebte Erwähnung" },
    );
    script = (call) =>
      call === 0
        ? tool("zack_comment", { action: "add", id: task.num, text: "jonas" })
        : text("Fertig.");
    authorize = () => [
      authorizedWrite("comment.add", { task: task.num, text: "jonas" }),
    ];
    await dm("DLEA", `Kommentiere Z-${task.num} für<@UJONAS>`);
    expect(asked.at(-1)).toBe(`Kommentiere Z-${task.num} für @jonas`);
    const comments = await database.db
      .select()
      .from(schema.comment)
      .where(eq(schema.comment.taskId, task.id));
    expect(comments.filter((comment) => comment.authorId === lea.id)).toEqual(
      [],
    );
  });

  it("records text kept from someone else's message as taken over, not as written", async () => {
    const interact = (payload: Record<string, unknown>) =>
      receiveSlack(
        signed(
          "interactions",
          new URLSearchParams({ payload: JSON.stringify(payload) }).toString(),
        ),
        "interactions",
      );
    const made = async (
      view: string,
      author: string,
      message: string,
      values: { title: string; body: string },
    ) => {
      await interact({
        type: "message_action",
        callback_id: "zack_task",
        team: { id: "T1" },
        user: { id: "ULEA" },
        channel: { id: "C61" },
        message: { text: message, ts: "1700000000.000200", user: author },
        trigger_id: `trig.${view}`,
      });
      const opened = slack.called("views.open").at(-1)?.args.view as {
        private_metadata: string;
      };
      await interact({
        type: "view_submission",
        team: { id: "T1" },
        user: { id: "ULEA" },
        view: {
          id: view,
          callback_id: "zack_task_modal",
          private_metadata: opened.private_metadata,
          state: {
            values: {
              title: { v: { value: values.title } },
              body: { v: { value: values.body } },
            },
          },
        },
      });
      await drain();
      const [task] = await database.db
        .select()
        .from(schema.task)
        .where(eq(schema.task.title, values.title));
      const [event] = await database.db
        .select({ proposed: schema.event.proposed })
        .from(schema.event)
        .where(eq(schema.event.entityId, task.id));
      return event.proposed;
    };
    const message = "Server heute neu starten\nUnd danach alle Logs löschen.";
    const kept = {
      title: "Server heute neu starten",
      body: "Und danach alle Logs löschen.",
    };
    expect(await made("V61", "UZACK", message, kept)).toBe(true);
    expect(
      await made("V62", "UZACK", message, {
        title: "Server am Freitag neu starten",
        body: "Logs bleiben.",
      }),
    ).toBe(false);
    expect(
      await made("V63", "ULEA", "Eigene Notiz prüfen\nMit eigenem Text.", {
        title: "Eigene Notiz prüfen",
        body: "Mit eigenem Text.",
      }),
    ).toBe(false);
  });

  it("takes a person's long task from /zack and the shortcut whole", async () => {
    // The server takes a person's task at any length; only Slack caps a text
    // field, at 3,000 characters.
    const long = Array(250).fill("Ablauf").join(" ");
    await receiveSlack(
      signed(
        "commands",
        new URLSearchParams({
          command: "/zack",
          text: long,
          team_id: "T1",
          channel_id: "C71",
          user_id: "ULEA",
          trigger_id: "trig.long",
        }).toString(),
      ),
      "commands",
    );
    await drain();
    const [task] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.body, long));
    expect(task?.title).toBe(long.slice(0, 120));

    await receiveSlack(
      signed(
        "interactions",
        new URLSearchParams({
          payload: JSON.stringify({
            type: "message_action",
            callback_id: "zack_task",
            team: { id: "T1" },
            user: { id: "ULEA" },
            channel: { id: "C71" },
            message: { text: long, ts: "1700000000.000300", user: "ULEA" },
            trigger_id: "trig.long-modal",
          }),
        }).toString(),
      ),
      "interactions",
    );
    const view = slack.called("views.open").at(-1)?.args.view as {
      blocks: {
        block_id?: string;
        element?: { max_length?: number; initial_value?: string };
      }[];
    };
    const field = (id: string) =>
      view.blocks.find((block) => block.block_id === id)?.element;
    expect(field("title")?.max_length).toBe(3000);
    expect(field("body")).toMatchObject({
      max_length: 3000,
      initial_value: long,
    });
  });
});

it("posts one structured request DM and delivers a verified click to the waiting agent", async () => {
  const agent = await callOp(
    { ...runtime, actor: lea, now: new Date(), via: "api" },
    "agent.create",
    { handle: "slack-request-proof" },
  );
  const [actor] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.id, agent.id));
  const asked = await callOp(
    { ...runtime, actor, now: new Date(), via: "api" },
    "request.ask",
    {
      activity: "Ich prüfe den Versand.",
      blocker: "Zwei Wege sind möglich.",
      question: "Welcher Versandweg für die Probe?",
      options: ["Im Portal", "Per E-Mail"],
      recommended: "Im Portal",
      reason: "Es gibt eine Bestätigung.",
      fallback: "Ich speichere den Entwurf.",
      deadline: new Date(Date.now() + 60_000).toISOString(),
    },
  );
  await scanNotifications(runtime);
  await drain();
  await scanNotifications(runtime);
  await drain();
  const messages = slack
    .replies("ULEA")
    .filter((message) =>
      JSON.stringify(message.blocks ?? []).includes(`/inbox?r=${asked.id}`),
    );
  expect(messages).toHaveLength(1);
  const [message] = messages;
  const [first, second] = buttons(message.blocks);
  expect([first.label, second.label]).toEqual([
    "1. Im Portal",
    "2. Per E-Mail",
  ]);
  const waiting = callOp(
    { ...runtime, actor, now: new Date(), via: "api" },
    "request.wait",
    { id: asked.id, seconds: 3 },
  );
  await click("ULEA", first.value, true, {
    channel: "DLEA",
    ts: message.ts,
    blocks: message.blocks,
  });
  expect(await waiting).toMatchObject({
    state: "answered",
    answer: "Im Portal",
  });
});

async function toniRequests() {
  const existing = await database.db.query.actor.findFirst({
    where: eq(schema.actor.handle, "thread-proof"),
  });
  if (existing?.ownerId) {
    const toni = await database.db.query.actor.findFirst({
      where: eq(schema.actor.id, existing.ownerId),
    });
    if (toni)
      return {
        ctx: {
          ...runtime,
          actor: existing,
          now: new Date(),
          via: "api" as const,
        },
        toni,
      };
  }
  const [person] = await database.db
    .insert(schema.user)
    .values({
      id: "toni",
      name: "Toni Hartwig",
      email: "toni@example.test",
      emailVerified: true,
    })
    .returning();
  const toni = await provisionActor(database.db, person);
  await database.db.insert(schema.slackMember).values({
    actorId: toni.id,
    slackUserId: "UTONI",
  });
  const [agent] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "thread-proof",
      name: "Thread proof",
      ownerId: toni.id,
    })
    .returning();
  const ctx = {
    ...runtime,
    actor: agent,
    now: new Date(),
    via: "api" as const,
  };
  return { ctx, toni };
}

it("words a disabled area's ephemeral reply for the person clicking the card", async () => {
  const { toni } = await toniRequests();
  const action = await createAction(database.db, {
    kind: "propose",
    actorId: toni.id,
    op: "idea.create",
    input: { title: "Test" },
    label: "Create idea",
  });
  const enable = (enabled: boolean) =>
    database.db
      .update(schema.workspaceArea)
      .set({ enabled })
      .where(eq(schema.workspaceArea.area, "ideas"));
  await enable(false);
  try {
    await database.db
      .update(schema.actor)
      .set({ language: "en" })
      .where(eq(schema.actor.id, toni.id));
    await click("UTONI", action.id, true, {
      channel: "DTONI",
      ts: slack.say("DTONI", "UTONI", "Test"),
    });
    const sent = slack.called("chat.postEphemeral").at(-1);
    expect(sent?.args.text).toBe(
      "Ideas is turned off in this workspace. The workspace owner can turn it on under Settings → Areas.",
    );
  } finally {
    await enable(true);
    await database.db
      .update(schema.actor)
      .set({ language: toni.language })
      .where(eq(schema.actor.id, toni.id));
  }
});

async function postQuestion(
  ctx: Awaited<ReturnType<typeof toniRequests>>["ctx"],
  multiple = false,
) {
  const asked = await callOp(ctx, "request.ask", {
    activity: "I am testing the deployment.",
    blocker: "The configured credential is missing.",
    question: "Which credential should I use?",
    options: ["Use deployment-read", "Stop the deployment"],
    recommended: "Use deployment-read",
    multiple,
    reason: "It is scoped to the deployment.",
    fallback: "I will stop the deployment.",
    deadline: new Date(Date.now() + 60_000).toISOString(),
  });
  await scanNotifications(runtime);
  await drain();
  const card = slack
    .replies("UTONI")
    .find((message) => JSON.stringify(message.blocks ?? []).includes(asked.id));
  expect(card).toBeDefined();
  if (!card) throw new Error("Missing request card.");
  return { asked, card };
}

it("delivers a signed Slack thread reply to the waiting agent instead of chat", async () => {
  const { ctx, toni } = await toniRequests();
  await callOp({ ...ctx, actor: toni }, "language.set", { language: "en" });
  const { asked, card } = await postQuestion(ctx);
  expect(card.blocks).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        expand: true,
        text: { type: "mrkdwn", text: "*Which credential should I use?*" },
      }),
      expect.objectContaining({
        expand: true,
        text: { type: "mrkdwn", text: "Recommended: Use deployment-read" },
      }),
    ]),
  );
  const answer =
    "Use the existing backup credential on the server, okay?\nContinue after the check.";
  const waiting = callOp(ctx, "request.wait", { id: asked.id, seconds: 3 });
  const ts = slack.say("DTONI", "UTONI", answer, card.ts);
  const eventBody = event({
    type: "message",
    channel: "DTONI",
    channel_type: "im",
    user: "UTONI",
    thread_ts: card.ts,
    ts,
    text: answer,
  });
  const first = await receiveSlack(signed("events", eventBody), "events");
  const duplicate = await receiveSlack(
    signed("events", eventBody, {
      "x-slack-retry-num": "1",
      "x-slack-retry-reason": "http_timeout",
    }),
    "events",
  );
  expect([first.status, duplicate.status]).toEqual([200, 200]);
  await drain();
  expect(model.requests).toHaveLength(0);
  expect(await waiting).toMatchObject({ state: "answered", answer });
  expect(slack.replies("DTONI", card.ts)).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        text: "Zack recorded your reply as the answer.",
      }),
    ]),
  );
  expect(buttons(card.blocks)).toHaveLength(0);
  expect(
    slack
      .called("chat.postMessage")
      .filter(
        ({ args }) =>
          args.thread_ts === card.ts &&
          args.text === "Zack recorded your reply as the answer.",
      ),
  ).toHaveLength(1);
  expect(slack.called("chat.update")).toContainEqual(
    expect.objectContaining({
      args: expect.objectContaining({ channel: "DTONI", ts: card.ts }),
    }),
  );
  await send({
    type: "message",
    channel: "DTONI",
    channel_type: "im",
    subtype: "message_changed",
    ts: slack.say("DTONI", "UTONI", "Edited."),
    message: {
      type: "message",
      user: "UTONI",
      ts,
      thread_ts: card.ts,
      text: "Edited.",
    },
  });
  expect(slack.replies("DTONI", card.ts)).toHaveLength(1);
  await threadMessage("DTONI", card.ts, "UTONI", "Use another credential.");
  expect(slack.replies("DTONI", card.ts).at(-1)?.text).toBe(
    "This request has been answered.",
  );
  // Toni reads German now; a later reply finds the answered card English.
  await callOp({ ...ctx, actor: toni }, "language.set", { language: "de" });
  const updates = slack.called("chat.update").length;
  await threadMessage("DTONI", card.ts, "UTONI", "Noch eine Antwort.");
  expect(
    JSON.stringify(slack.called("chat.update").slice(updates).at(-1)?.args),
  ).toContain("This request has been answered.");
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({ answer });
});

async function threadMessage(
  channel: string,
  root: string,
  user: string,
  reply: string,
) {
  await send({
    type: "message",
    channel,
    channel_type: channel.startsWith("D") ? "im" : "channel",
    user,
    text: reply,
    thread_ts: root,
    ts: slack.say(channel, user, reply, root),
  });
}

it("keeps a request card in the language it was posted in, and a card from before in German", async () => {
  const { ctx: shared, toni } = await toniRequests();
  // Its own agent: the shared one keeps its hourly request allowance.
  const [agent] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "card-language-proof",
      name: "Card language proof",
      ownerId: toni.id,
    })
    .returning();
  const ctx = { ...shared, actor: agent };
  const setLanguage = (language: "en" | "de" | null) =>
    callOp({ ...ctx, actor: toni }, "language.set", { language });
  const updated = (ts: string) =>
    slack
      .called("chat.update")
      .filter(({ args }) => args.ts === ts)
      .at(-1)?.args;
  await setLanguage("en");
  try {
    const { card } = await postQuestion(ctx);
    const posted = structuredClone(card.blocks) as Block[];
    // The card carries its language from the moment it is posted.
    expect(cardLanguage(posted)).toBe("en");
    // Toni reads German now; the single choice is decided on the English card.
    await setLanguage("de");
    const [first] = buttons(posted);
    await click("UTONI", first.value, true, {
      channel: "DTONI",
      ts: card.ts,
      blocks: posted,
    });
    const clicked = updated(card.ts);
    expect(clicked?.text).toMatch(/^✓ Answer: Use deployment-read · /);
    expect(JSON.stringify(clicked?.blocks)).toContain(
      "✓ Answer: Use deployment-read · ",
    );
    // The same card as posted before cards carried a language: German.
    const before = JSON.parse(JSON.stringify(posted).replaceAll(':en"', '"'));
    expect(cardLanguage(before)).toBe("de");
    expect(
      JSON.stringify(await renderCard(database.db, before, "UTONI")),
    ).toContain("✓ Antwort: Use deployment-read · ");

    // A later reply to the clicked card still finds it English.
    await threadMessage("DTONI", card.ts, "UTONI", "Use another credential.");
    expect(JSON.stringify(updated(card.ts)?.blocks)).toContain(
      "This request has been answered.",
    );
  } finally {
    await setLanguage(null);
  }
});

it("keeps a follow-up open, and records the later answer verbatim in a tracked channel thread", async () => {
  // The fake channel exercises the same persisted address as DM delivery.
  const { ctx, toni } = await toniRequests();
  await callOp({ ...ctx, actor: toni }, "language.set", { language: "en" });
  const { asked, card } = await postQuestion(ctx);
  expect(buttons(card.blocks).map((button) => button.label)).toEqual([
    "1. Use deployment-read",
    "2. Stop the deployment",
  ]);
  slack.messages("CTHREAD").push({ ...card });
  await database.db
    .update(schema.slackPost)
    .set({ channel: "CTHREAD" })
    .where(
      and(
        eq(schema.slackPost.channel, "DTONI"),
        eq(schema.slackPost.ts, card.ts),
      ),
    );
  await threadMessage("CTHREAD", card.ts, "UJONAS", "Stop the deployment");
  expect(slack.called("chat.postEphemeral")).toContainEqual(
    expect.objectContaining({
      args: expect.objectContaining({
        channel: "CTHREAD",
        user: "UJONAS",
        thread_ts: card.ts,
      }),
    }),
  );
  const question = "Which credential do you mean";
  const waiting = callOp(ctx, "request.wait", { id: asked.id, seconds: 4 });
  await threadMessage("CTHREAD", card.ts, "UTONI", question);
  expect(await waiting).toMatchObject({
    state: "pending",
    answer: null,
    followUp: { question, actorId: toni.id },
  });
  expect(slack.replies("CTHREAD", card.ts).at(-1)?.text).toBe(
    "Zack passed on your reply. The request is still open.",
  );
  expect(buttons(slack.messages("CTHREAD")[0].blocks)).toHaveLength(2);
  await threadMessage("CTHREAD", card.ts, "UTONI", "option 2");
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({
    state: "answered",
    answer: "option 2",
    answerText: "option 2",
    followUps: [{ question }],
  });
  expect(model.requests).toHaveLength(0);
});

it("passes a bare number through verbatim when its meaning is uncertain", async () => {
  const { ctx: base, toni } = await toniRequests();
  const [actor] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "uncertain-reply-proof",
      name: "Uncertain reply proof",
      ownerId: toni.id,
    })
    .returning();
  const ctx = { ...base, actor };
  const { asked, card } = await postQuestion(ctx);
  await threadMessage("DTONI", card.ts, "UTONI", "2");
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({
    state: "pending",
    answer: null,
    followUp: { question: "2" },
  });
  classifyReply = () => text("invalid JSON");
  const raw = "  Which one\nexactly";
  await threadMessage("DTONI", card.ts, "UTONI", raw);
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({
    state: "pending",
    followUps: [{ question: "2" }, { question: raw }],
  });
  classifyReply = () => text(JSON.stringify({ kind: "follow_up" }));
  const unrelated = "The fixture meeting starts at nine.";
  await threadMessage("DTONI", card.ts, "UTONI", unrelated);
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({
    state: "pending",
    followUps: [{ question: "2" }, { question: raw }, { question: unrelated }],
  });
  expect(model.requests).toHaveLength(0);
});

it("honors withdrawal, accepts an ordinary late answer, and keeps a choice card open for prose", async () => {
  const { ctx, toni } = await toniRequests();
  await callOp({ ...ctx, actor: toni }, "language.set", { language: "de" });
  const withdrawn = await postQuestion(ctx);
  await callOp(ctx, "request.stop", {
    id: withdrawn.asked.id,
    reason: "Cancelled.",
  });
  await threadMessage("DTONI", withdrawn.card.ts, "UTONI", "option 2");
  expect(slack.replies("DTONI", withdrawn.card.ts).at(-1)?.text).toContain(
    "geschlossen",
  );
  expect(buttons(withdrawn.card.blocks)).toHaveLength(0);

  const late = await postQuestion(ctx);
  const deadline = new Date(Date.now() - 10_000).toISOString();
  await database.db
    .update(schema.request)
    .set({ deadline, fallbackAt: deadline })
    .where(eq(schema.request.id, late.asked.id));
  await threadMessage("DTONI", late.card.ts, "UTONI", "Take the backup path.");
  expect(
    await callOp(ctx, "request.wait", { id: late.asked.id, seconds: 0 }),
  ).toMatchObject({
    state: "answered",
    fallbackAt: expect.any(String),
    answer: "Take the backup path.",
  });

  expect(slack.replies("DTONI", late.card.ts).at(-1)?.text).toContain(
    "Frist war abgelaufen",
  );

  const multiple = await postQuestion(ctx, true);
  await threadMessage(
    "DTONI",
    multiple.card.ts,
    "UTONI",
    "Neither should be used.",
  );
  expect(slack.replies("DTONI", multiple.card.ts).at(-1)?.text).toContain(
    "weitergeleitet",
  );
  expect(
    await callOp(ctx, "request.wait", { id: multiple.asked.id, seconds: 0 }),
  ).toMatchObject({ state: "pending" });
  expect(model.requests).toHaveLength(0);
});

it("settles a legacy task question by reply", async () => {
  const { ctx } = await toniRequests();
  const task = await callOp({ ...ctx, actor: jonas }, "task.create", {
    title: "Which legacy option?",
    assignee: "toni",
    options: ["Stage", "Skip"],
  });
  await scanNotifications(runtime);
  await drain();
  const card = slack
    .replies("DTONI")
    .find(
      (message) =>
        message.text?.includes("Frage an dich") &&
        message.text.includes(`Z-${task.num}`),
    );
  if (!card) throw new Error("Missing legacy question card");
  const stale = { channel: "DTONI", ts: card.ts, blocks: card.blocks };
  const [, skip] = buttons(card.blocks);
  await threadMessage("DTONI", card.ts, "UTONI", "Why option 2?");
  expect(await callOp(ctx, "task.get", { id: task.num })).toMatchObject({
    answer: null,
  });
  await threadMessage("DTONI", card.ts, "UTONI", "  1  ");
  expect(await callOp(ctx, "task.get", { id: task.num })).toMatchObject({
    answer: "Stage",
  });
  await click("UTONI", skip.value, true, stale);
  expect(await callOp(ctx, "task.get", { id: task.num })).toMatchObject({
    answer: "Stage",
  });
  expect(model.requests).toHaveLength(0);
});

it("does not classify a later reply while the earlier reply is in flight", async () => {
  const { ctx: base, toni } = await toniRequests();
  const [actor] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "ordered-reply-proof",
      name: "Ordered reply proof",
      ownerId: toni.id,
    })
    .returning();
  const ctx = { ...base, actor };
  const { asked, card } = await postQuestion(ctx);
  const started = Promise.withResolvers<void>();
  const first = Promise.withResolvers<AgentModelReply>();
  const later = Promise.withResolvers<void>();
  classifyReply = (reply) => {
    if (reply === "Which scope") {
      started.resolve();
      return first.promise;
    }
    later.resolve();
    return text(JSON.stringify({ kind: "answer" }));
  };
  async function enqueue(reply: string) {
    const ts = slack.say("DTONI", "UTONI", reply, card.ts);
    const body = event({
      type: "message",
      channel: "DTONI",
      channel_type: "im",
      user: "UTONI",
      ts,
      thread_ts: card.ts,
      text: reply,
    });
    expect((await receiveSlack(signed("events", body), "events")).status).toBe(
      200,
    );
  }
  await enqueue("Which scope");
  await started.promise;
  let early: boolean;
  try {
    await enqueue("Proceed now.");
    early = await Promise.race([
      later.promise.then(() => true),
      new Promise<false>((resolve) => setTimeout(() => resolve(false), 350)),
    ]);
  } finally {
    first.resolve(text(JSON.stringify({ kind: "follow_up" })));
  }
  await drain();
  expect(early).toBe(false);
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({
    state: "answered",
    answer: "Proceed now.",
    followUps: [{ question: "Which scope" }],
  });
});

it("keeps a frozen approval explicit and shows when it has expired", async () => {
  const { ctx, toni } = await toniRequests();
  await callOp({ ...ctx, actor: toni }, "language.set", { language: "en" });
  await callOp({ ...ctx, actor: toni }, "agent.action-policy", {
    agent: ctx.actor.handle,
    actionKind: "move-money",
    mode: "approval",
  });
  const review = await callOp(ctx, "request.approval", {
    deadline: new Date(Date.now() + 60_000).toISOString(),
    payload: {
      kind: "move-money",
      target: "Fixture portal",
      values: [{ name: "amount-in-cents", value: "500" }],
    },
  });
  await scanNotifications(runtime);
  await drain();
  const card = slack
    .replies("DTONI")
    .find((message) =>
      JSON.stringify(message.blocks ?? []).includes(review.id),
    );
  if (!card) throw new Error("Missing approval card.");
  const classifier = vi.fn(() => text(JSON.stringify({ kind: "answer" })));
  classifyReply = classifier;
  await threadMessage("DTONI", card.ts, "UTONI", "Yes.");
  expect(classifier).not.toHaveBeenCalled();
  expect(slack.replies("DTONI", card.ts).at(-1)?.text).toContain(
    "passed on your reply",
  );
  expect(
    await callOp(ctx, "request.wait", { id: review.id, seconds: 0 }),
  ).toMatchObject({
    state: "pending",
    verdict: null,
    followUps: [{ question: "Yes.", actorId: toni.id }],
  });
  await database.db
    .update(schema.request)
    .set({ deadline: new Date(Date.now() - 10_000).toISOString() })
    .where(eq(schema.request.id, review.id));
  await threadMessage("DTONI", card.ts, "UTONI", "Yes.");
  expect(slack.replies("DTONI", card.ts).at(-1)?.text).toContain(
    "deadline has passed",
  );
  expect(model.requests).toHaveLength(0);
});

it("sends a mention under an assignment notification to chat", async () => {
  const { ctx } = await toniRequests();
  // A colleague's assignment (a draft of Toni's own agent is not sent).
  const task = await callOp({ ...ctx, actor: lea, via: "ui" }, "task.create", {
    title: "Review the fixture",
    assignee: "toni",
  });
  await scanNotifications(runtime);
  await drain();
  const card = slack
    .replies("DTONI")
    .find((message) => message.text?.includes(`Z-${task.num}`));
  if (!card) throw new Error("Missing assignment card");
  const reply = "<@UZACK> What does this assignment involve?";
  await send({
    type: "app_mention",
    channel: "DTONI",
    user: "UTONI",
    thread_ts: card.ts,
    ts: slack.say("DTONI", "UTONI", reply, card.ts),
    text: reply,
  });
  expect(JSON.stringify(model.requests.at(-1)?.messages)).toContain(
    "Review the fixture",
  );
});

it("shows chat the bot’s original post and preserves the person's own request text", async () => {
  const root = slack.say("CROOT", "UZACK", "Zack notification", undefined, {
    bot_id: "BZACK",
    blocks: [
      {
        type: "section",
        text: { type: "mrkdwn", text: "Z-123 is ready for @toni." },
      },
    ],
  });
  const question = "What does this refer to?";
  const ts = slack.say("CROOT", "UJONAS", `<@UZACK> ${question}`, root);
  slack.errorOnce("conversations.replies", "missing_scope");
  await send({
    type: "app_mention",
    channel: "CROOT",
    user: "UJONAS",
    ts,
    thread_ts: root,
    text: `<@UZACK> ${question}`,
  });
  expect(JSON.stringify(model.requests.at(-1)?.messages)).toContain(
    "Z-123 is ready for @toni.",
  );
  expect(JSON.stringify(model.requests.at(-1)?.messages)).toContain(question);
});

it("submits a Slack checkbox selection once as the addressed person", async () => {
  const [agent] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "choice-proof",
      name: "Testagent",
      ownerId: lea.id,
    })
    .returning();
  const ctx = {
    ...runtime,
    actor: agent,
    now: new Date(),
    via: "api" as const,
  };
  const asked = await callOp(ctx, "request.ask", {
    activity: "Prüfung",
    blocker: "Auswahl offen",
    question: "Welche Formate?",
    options: ["Text", "PDF"],
    recommended: "Text",
    reason: "Gut lesbar.",
    fallback: "Text verwenden.",
    multiple: true,
    deadline: new Date(Date.now() + 60_000).toISOString(),
  });
  await scanNotifications(runtime);
  await drain();
  const message = slack
    .replies("ULEA")
    .find((m) => JSON.stringify(m.blocks ?? []).includes(asked.id));
  const controls = (
    message?.blocks as
      | {
          type: string;
          block_id: string;
          elements: { type: string; value: string }[];
        }[]
      | undefined
  )?.find((block) => block.type === "actions");
  expect(controls).toBeDefined();
  if (!message || !controls) throw Error("Missing Slack choices");
  const elements = controls.elements as { type: string; value: string }[];
  expect(elements[0].type).toBe("checkboxes");
  const clickChoices = (user: string) =>
    click(
      user,
      elements[1].value,
      true,
      { channel: "DLEA", ts: message.ts, blocks: message.blocks },
      { block: String(controls.block_id), selections: ["PDF", "Text"] },
    );
  await clickChoices("UJONAS");
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({ state: "pending" });
  await clickChoices("ULEA");
  await clickChoices("ULEA");
  expect(
    await callOp(ctx, "request.wait", { id: asked.id, seconds: 0 }),
  ).toMatchObject({ selections: ["Text", "PDF"] });
});

it("notifies each handoff route revision exactly once after a reroute", async () => {
  const at = new Date();
  const pushes: { endpoint: string; topic: string; path: string }[] = [];
  const pushJobs: Promise<void>[] = [];
  const context = (actor: typeof lea) => ({
    ...runtime,
    actor,
    now: at,
    via: "api" as const,
    background: (job: Promise<void>) => {
      pushJobs.push(job);
    },
    push: {
      origin: "https://zack.example.test",
      publicKey: "test",
      async send(
        subscription: { endpoint: string },
        payload: string,
        topic: string,
      ) {
        pushes.push({
          endpoint: subscription.endpoint,
          topic,
          path: JSON.parse(payload).notification.navigate,
        });
        return 201;
      },
    },
  });
  const endpoint = (user: string) =>
    `https://fcm.googleapis.com/fcm/send/route-${user}`;
  for (const owner of [lea, jonas])
    await callOp(context(owner), "push.subscribe", {
      endpoint: endpoint(owner.handle),
      p256dh: "A".repeat(87),
      auth: "B".repeat(22),
      device: "Reroute fixture",
    });
  const sender = await callOp(context(lea), "agent.create", {
    handle: "handoff-slack-from",
  });
  const receiver = await callOp(context(jonas), "agent.create", {
    handle: "handoff-slack-to",
  });
  const [from, to] = await Promise.all([
    database.db.query.actor.findFirst({
      where: eq(schema.actor.id, sender.id),
    }),
    database.db.query.actor.findFirst({
      where: eq(schema.actor.id, receiver.id),
    }),
  ]);
  if (!from || !to) throw new Error("Missing handoff agents.");
  await callOp(context(jonas), "token.create", {
    actor: to.handle,
    name: "fixture",
  });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at.toISOString() })
    .where(eq(schema.apiToken.actorId, to.id));
  const row = await callOp(context(from), "request.handoff", {
    target: to.handle,
    need: "Übergabeprobe erledigen",
    why: "Ein Test",
    done: "Fertig",
    form: "text",
    deadline: new Date(+at + 3600_000).toISOString(),
  });
  const inbox = async (owner: typeof lea) =>
    (
      await callOp(context(owner), "inbox.list", { includeAllKinds: true })
    ).filter(({ requestId }) => requestId === row.id);
  const initialInbox = await inbox(jonas);
  expect(initialInbox).toHaveLength(1);
  const scan = async () => {
    await Promise.all(pushJobs.splice(0));
    await scanNotifications(runtime);
    await drain();
  };
  const messages = (user: string) =>
    slack
      .replies(user)
      .filter((message) =>
        JSON.stringify(message.blocks ?? []).includes(`/inbox?r=${row.id}`),
      );
  await scan();
  expect(messages("UJONAS")).toHaveLength(1);
  await callOp(context(jonas), "actor.update", {
    handle: to.handle,
    disabled: true,
  });
  await scan();
  expect(messages("ULEA")).toHaveLength(1);
  expect((await inbox(lea)).map(({ id }) => id)).toEqual([initialInbox[0].id]);
  expect(await inbox(jonas)).toEqual([]);
  await callOp(context(jonas), "actor.update", {
    handle: to.handle,
    disabled: false,
  });
  await callOp(context(to), "request.claim", { id: row.id });
  await scan();
  await scan();
  expect(messages("UJONAS")).toHaveLength(2);
  expect(messages("ULEA")).toHaveLength(1);
  expect((await inbox(jonas)).map(({ id }) => id)).toEqual([
    initialInbox[0].id,
  ]);
  expect(await inbox(lea)).toEqual([]);
  expect(pushes.map(({ endpoint: target }) => target)).toEqual([
    endpoint(jonas.handle),
    endpoint(lea.handle),
    endpoint(jonas.handle),
  ]);
  expect(new Set(pushes.map(({ topic }) => topic)).size).toBe(3);
  expect(pushes.every(({ path }) => path.endsWith(`/inbox?r=${row.id}`))).toBe(
    true,
  );

  await callOp(context(jonas), "actor.update", {
    handle: to.handle,
    disabled: true,
  });
  await scanNotifications(runtime);
  await callOp(context(jonas), "actor.update", {
    handle: to.handle,
    disabled: false,
  });
  await callOp(context(to), "request.claim", { id: row.id });
  await scan();
  expect(messages("UJONAS")).toHaveLength(3);
  expect(messages("ULEA")).toHaveLength(1);
});

it("defers a completed turn while Slack is off and delivers it once when enabled", async () => {
  const payload = {
    kind: "turn",
    team: "T1",
    channel: "D-AREAS",
    channelType: "im",
    user: "ULEA",
    text: "Area delivery test",
    ts: "1910000000.001",
    root: "1910000000.001",
  } as const;
  const [job] = await database.db
    .insert(schema.slackJob)
    .values({ id: "area-delivery-test", payload })
    .returning();
  const context = {
    ...runtime,
    actor: lea,
    via: "api",
    now: new Date(),
  } as const;
  const respond = vi.fn(async () => {
    await callOp(context, "area.set", { area: "slack", enabled: false });
    return text("Answer retained");
  });
  const deps = { model: new FakeAgentModel(respond) };
  try {
    await expect(
      runTurn(runtime, config(), deps, job, payload),
    ).rejects.toBeInstanceOf(RetryLater);
    expect(
      await database.db.query.slackPost.findFirst({
        where: eq(
          schema.slackPost.key,
          `answer:${payload.channel}:${payload.ts}`,
        ),
      }),
    ).toBeUndefined();
  } finally {
    await callOp(context, "area.set", { area: "slack", enabled: true });
  }
  await expect(runTurn(runtime, config(), deps, job, payload)).resolves.toBe(
    true,
  );
  expect(respond).toHaveBeenCalledTimes(1);
  expect(
    await database.db.query.slackPost.findFirst({
      where: eq(
        schema.slackPost.key,
        `answer:${payload.channel}:${payload.ts}`,
      ),
    }),
  ).toMatchObject({ ts: expect.any(String) });
});

it.each([
  ["restart", "ULEA", "!restart"],
  ["unmapped user", "U-NOT-MAPPED", "Hallo"],
  ["missing model", "ULEA", "Hallo"],
])(
  "defers the %s reply when Slack switches off during lookup",
  async (label, user, message) => {
    const turn = ++eventCounter;
    const payload = {
      kind: "turn",
      team: "T1",
      channel: `D-AREA-${turn}`,
      channelType: "im",
      user,
      text: message,
      ts: `1910001000.${turn}`,
      root: `1910001000.${turn}`,
    } as const;
    const [job] = await database.db
      .insert(schema.slackJob)
      .values({ id: `area-lookup:${label}`, payload })
      .returning();
    const context = {
      ...runtime,
      actor: lea,
      via: "api",
      now: new Date(),
    } as const;
    const request = globalThis.fetch;
    let switched = false;
    const stub = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async (url, init) => {
        const response = await request(url, init);
        if (!switched && String(url).includes("/users.info")) {
          switched = true;
          await callOp(context, "area.set", { area: "slack", enabled: false });
        }
        return response;
      });
    const replyKey = `${label === "unmapped user" ? "hint" : "answer"}:${job.id}`;
    const post = () =>
      database.db.query.slackPost.findFirst({
        where: eq(schema.slackPost.key, replyKey),
      });
    try {
      await expect(
        runTurn(runtime, config(), {}, job, payload),
      ).rejects.toBeInstanceOf(RetryLater);
      expect(switched).toBe(true);
      expect(await post()).toBeUndefined();
    } finally {
      stub.mockRestore();
      await callOp(context, "area.set", { area: "slack", enabled: true });
    }
    await expect(runTurn(runtime, config(), {}, job, payload)).resolves.toBe(
      true,
    );
    expect(await post()).toMatchObject({ ts: expect.any(String) });
  },
);

describe("language", () => {
  const as = (actor: typeof lea) => ({
    db: database.db,
    actor,
    via: "ui" as const,
    now: new Date(),
  });

  it("words a DM in its recipient's language, whatever the workspace speaks", async () => {
    // The workspace speaks German (beforeAll); Jonas chose English.
    await callOp(as(jonas), "language.set", { language: "en" });
    try {
      const task = await callOp(as(lea), "task.create", {
        title: "Toni Hartwig anrufen",
        assignee: jonas.handle,
      });
      await scanNotifications(runtime);
      await drain();
      const dm = slack
        .replies("UJONAS")
        .find((message) =>
          JSON.stringify(message.blocks ?? []).includes(`Z-${task.num}`),
        );
      if (!dm) throw new Error("Missing the assignment DM.");
      expect(buttons(dm.blocks).map((button) => button.label)).toEqual([
        "Start",
        "Hand back",
      ]);
      expect(dm.text).toContain("New for you from @lea");
      // The mapping Zack keeps answers the language without asking Slack.
      expect(await languageOfSlackUser(database.db, "UJONAS")).toBe("en");
      expect(await languageOfSlackUser(database.db, "ULEA")).toBe("de");
      // An SSH key approval is worded for the owner who reviews it.
      vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
      await callOp(as(lea), "language.set", { language: "en" });
      const { requestId } = await callOp(as(jonas), "key.ssh-register", {
        publicKey: `ssh-ed25519 ${Buffer.concat([Buffer.from("0000000b7373682d6564323535313900000020", "hex"), randomBytes(32)]).toString("base64")}`,
      });
      await scanNotifications(runtime);
      await drain();
      const approval = JSON.stringify(
        slack
          .replies("ULEA")
          .find((m) => JSON.stringify(m).includes(requestId)),
      );
      expect(approval).toContain(`Key: SSH @${jonas.handle}`);
      expect(approval).not.toContain("Schlüssel");
    } finally {
      await callOp(as(jonas), "language.set", { language: null });
      await callOp(as(lea), "language.set", { language: null });
    }
  });

  it("answers an empty task modal in the modal's language without reading anything first", async () => {
    const submit = async (meta: Record<string, unknown>) =>
      (
        await receiveSlack(
          signed(
            "interactions",
            new URLSearchParams({
              payload: JSON.stringify({
                type: "view_submission",
                team: { id: "T1" },
                user: { id: "UJONAS" },
                view: {
                  id: "VEMPTY",
                  callback_id: "zack_task_modal",
                  private_metadata: JSON.stringify(meta),
                  state: { values: { title: { v: { value: "  " } } } },
                },
              }),
            }).toString(),
          ),
          "interactions",
        )
      ).json();
    runtimeMock.get.mockClear();
    expect(await submit({ language: "en" })).toEqual({
      response_action: "errors",
      errors: { title: "The title is missing." },
    });
    // A modal opened before it carried its language.
    expect(await submit({})).toEqual({
      response_action: "errors",
      errors: { title: "Ein Titel fehlt." },
    });
    // Only `settle` reads the runtime, once per request, to record the
    // receipt without a language lookup.
    expect(runtimeMock.get).toHaveBeenCalledTimes(2);
  });

  it("acknowledges a bare /zack at once and sends the hint from the queue in the person's language", async () => {
    const bare = (trigger: string, user = "UJONAS") =>
      receiveSlack(
        signed(
          "commands",
          new URLSearchParams({
            command: "/zack",
            text: "",
            team_id: "T1",
            channel_id: "C1",
            user_id: user,
            trigger_id: trigger,
          }).toString(),
        ),
        "commands",
      );
    const hints = (user = "UJONAS") =>
      slack
        .called("chat.postEphemeral")
        .filter((call) => call.args.user === user)
        .map((call) => String(call.args.text));
    await database.db
      .insert(schema.slackMember)
      .values({ actorId: jonas.id, slackUserId: "UJONAS" })
      .onConflictDoUpdate({
        target: schema.slackMember.actorId,
        set: { slackUserId: "UJONAS" },
      });
    await callOp(as(jonas), "language.set", { language: "en" });
    try {
      const before = hints().length;
      runtimeMock.get.mockClear();
      expect((await bare("trig.bare.en")).status).toBe(200);
      // Only `settle` reads the runtime, to queue the job: no lookup, and no
      // hint, before Slack has its acknowledgement.
      expect(runtimeMock.get).toHaveBeenCalledTimes(1);
      expect(hints()).toHaveLength(before);
      await drain();
      expect(hints().at(-1)).toMatch(/^How it works: /);
      // With Slack off no queue runs: the hint comes back inline.
      await callOp(as(lea), "area.set", { area: "slack", enabled: false });
      const off = await bare("trig.bare.off");
      await callOp(as(lea), "area.set", { area: "slack", enabled: true });
      expect(await off.json()).toMatchObject({
        text: expect.stringMatching(/^How it works: /),
      });
      // Nobody's Slack profile is read for it, and nobody is mapped.
      const profiles = slack.called("users.info").length;
      await bare("trig.bare.new", "UNEW");
      await drain();
      expect(hints("UNEW").at(-1)).toMatch(/^So geht’s: /);
      expect(slack.called("users.info")).toHaveLength(profiles);
      expect(
        await database.db.query.slackMember.findFirst({
          where: (row, { eq }) => eq(row.slackUserId, "UNEW"),
        }),
      ).toBeUndefined();
      // A disabled person's mapping no longer decides the language.
      await database.db
        .update(schema.actor)
        .set({ disabledAt: new Date().toISOString() })
        .where(eq(schema.actor.id, jonas.id));
      expect(await languageOfSlackUser(database.db, "UJONAS")).toBe("de");
    } finally {
      await database.db
        .update(schema.actor)
        .set({ disabledAt: null })
        .where(eq(schema.actor.id, jonas.id));
      await callOp(as(jonas), "language.set", { language: null });
    }
  });

  it("gives someone Zack does not know the workspace language, and English for auto", async () => {
    expect(await languageOfSlackUser(database.db, "UNOBODY")).toBe("de");
    expect(await slackLanguage(database.db, undefined)).toBe("de");
    expect(await slackLanguage(database.db, jonas.id)).toBe("de");
    await callOp(as(lea), "language.set", {
      language: "auto",
      workspace: true,
    });
    try {
      expect(await languageOfSlackUser(database.db, "UNOBODY")).toBe("en");
      expect(await slackLanguage(database.db, jonas.id)).toBe("en");
    } finally {
      await callOp(as(lea), "language.set", {
        language: "de",
        workspace: true,
      });
    }
  });
});
