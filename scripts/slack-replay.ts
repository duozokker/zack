import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { startFakeSlack } from "../apps/web/src/server/slack/fake-slack.ts";
import { signSlackBody } from "../apps/web/src/server/slack/signature.ts";
import {
  callOp,
  createDb,
  provisionActor,
  schema,
} from "../packages/core/src/index.ts";

// Replays the main Slack conversations end to end against a local Zack server and
// an in-memory Slack API. `--live`: the server uses the real model, so answers are
// checked for effect rather than wording.

const live = process.argv.includes("--live");
const appUrl = new URL(process.env.BETTER_AUTH_URL ?? "http://localhost:4324");
const dbUrl = new URL(
  process.env.DATABASE_URL ?? "postgres://zack:zack@127.0.0.1:54417/zack_slack",
);
const apiUrl = new URL(
  process.env.SLACK_API_BASE_URL || "http://127.0.0.1:4327/api",
);
const local = (url: URL) => ["localhost", "127.0.0.1"].includes(url.hostname);
if (
  !local(appUrl) ||
  !local(dbUrl) ||
  apiUrl.hostname !== "127.0.0.1" ||
  !["/zack_slack", "/zack_ai"].includes(dbUrl.pathname)
)
  throw new Error(
    "Der Replay läuft nur lokal: Server auf localhost, Datenbank zack_slack oder zack_ai, Slack-Attrappe auf 127.0.0.1.",
  );

const secret = process.env.SLACK_SIGNING_SECRET || "zack-local-replay";
const token = process.env.SLACK_BOT_TOKEN || "xoxb-local-replay";
const team = "TREPLAY";
const run = randomUUID().replace(/-/g, "").slice(0, 8).toUpperCase();
const slack = await startFakeSlack({
  token,
  team,
  port: Number(apiUrl.port),
  users: {
    UTONI: { name: "Toni Hartwig", email: "toni@example.test" },
    UJONAS: { name: "Jonas Weber", email: "jonas@example.test" },
    UMAL: { name: "Mallory Fremd", email: "mallory@example.invalid" },
  },
});

let events = 0;
async function signed(
  path: string,
  body: string,
  headers: Record<string, string> = {},
) {
  const stamp = String(Math.floor(Date.now() / 1000));
  const response = await fetch(new URL(`/api/slack/${path}`, appUrl), {
    method: "POST",
    headers: {
      "content-type":
        path === "events"
          ? "application/json"
          : "application/x-www-form-urlencoded",
      "x-slack-request-timestamp": stamp,
      "x-slack-signature": signSlackBody(
        secret,
        stamp,
        new TextEncoder().encode(body),
      ),
      ...headers,
    },
    body,
    signal: AbortSignal.timeout(3_000),
  });
  // Always read the body, so pooled connections stay usable.
  const text = await response.text();
  return {
    status: response.status,
    json: () => (text ? JSON.parse(text) : null),
  };
}
async function event(
  payload: Record<string, unknown>,
  headers?: Record<string, string>,
) {
  const started = Date.now();
  const response = await signed(
    "events",
    JSON.stringify({
      type: "event_callback",
      team_id: team,
      api_app_id: "AREPLAY",
      event_id: `Ev${run}${++events}`,
      authorizations: [{ is_bot: true, user_id: "UZACK" }],
      event: payload,
    }),
    headers,
  );
  assert.equal(response.status, 200);
  assert.ok(Date.now() - started < 3_000, "Slack needs the ack within 3 s");
}
async function interact(payload: Record<string, unknown>) {
  const response = await signed(
    "interactions",
    new URLSearchParams({
      payload: JSON.stringify({
        team: { id: team },
        api_app_id: "AREPLAY",
        ...payload,
      }),
    }).toString(),
  );
  assert.equal(response.status, 200);
  return response;
}
async function waitFor<T>(
  check: () => T | undefined | false,
  what: string,
  ms = live ? 120_000 : 30_000,
) {
  const deadline = Date.now() + ms;
  for (;;) {
    const value = check();
    if (value) return value;
    if (Date.now() > deadline) throw new Error(`Zeitüberschreitung: ${what}`);
    await Bun.sleep(150);
  }
}
type Message = ReturnType<typeof slack.replies>[number];
const done = (channel: string, thread?: string) =>
  slack.replies(channel, thread).filter((message) => !message.streaming);
function buttons(message: Message) {
  return (message.blocks ?? []).flatMap((block) =>
    (
      (block as { elements?: { value?: string; text?: { text: string } }[] })
        .elements ?? []
    )
      .filter((element) => element.value)
      .map((element) => ({
        value: element.value as string,
        label: element.text?.text ?? "",
      })),
  );
}
function show(title: string, said: string, message: Message) {
  const progress = (message.chunks ?? []).flatMap((chunk) => {
    const item = chunk as {
      type: string;
      id?: string;
      title?: string;
      status?: string;
    };
    return item.type === "task_update" && item.status !== "in_progress"
      ? [`${item.status === "complete" ? "✓" : "✗"} ${item.title}`]
      : [];
  });
  console.log(`\n▶ ${title}\n  Mensch: ${said}`);
  if (progress.length) console.log(`  Fortschritt: ${progress.join(" · ")}`);
  console.log(`  Zack: ${(message.text ?? "").replace(/\n/g, "\n        ")}`);
  const labels = buttons(message).map((button) => `[${button.label}]`);
  if (labels.length) console.log(`  Buttons: ${labels.join(" ")}`);
}
async function click(
  user: string,
  value: string,
  message: Message,
  channel: string,
) {
  await interact({
    type: "block_actions",
    user: { id: user },
    trigger_id: `${run}.${Math.random()}`,
    container: { type: "message", channel_id: channel, message_ts: message.ts },
    message: { blocks: message.blocks },
    actions: [
      { action_id: "zack:yes", value, action_ts: String(Date.now() / 1000) },
    ],
  });
}
async function dm(
  user: string,
  text: string,
  extra: Record<string, unknown> = {},
) {
  const channel = `D${user.slice(1)}`;
  const ts = slack.say(channel, user, text, undefined, extra);
  await event({
    type: "message",
    channel_type: "im",
    user,
    channel,
    ts,
    text,
    ...extra,
  });
  const [answer] = await waitFor(() => {
    const replies = done(channel, ts);
    return replies.length ? replies : undefined;
  }, `Antwort auf „${text}“`);
  return { channel, ts, answer };
}
async function mention(
  channel: string,
  user: string,
  text: string,
  thread?: string,
) {
  const full = `<@UZACK> ${text}`;
  const ts = slack.say(channel, user, full, thread);
  await event({
    type: "app_mention",
    user,
    channel,
    ts,
    thread_ts: thread,
    text: full,
  });
  const root = thread ?? ts;
  const before = done(channel, root).length;
  const answer = await waitFor(
    () => done(channel, root)[before],
    `Antwort auf „${text}“`,
  );
  return { ts, root, answer };
}
const taskBy = async (title: string) =>
  (await db.select().from(schema.task)).filter((task) => task.title === title);

const connection = createDb(dbUrl.toString());
const { db } = connection;
try {
  // Seed: two verified people, a project and one wiki page.
  for (const [id, name, email] of [
    ["replay-toni", "Toni Hartwig", "toni@example.test"],
    ["replay-jonas", "Jonas Weber", "jonas@example.test"],
  ]) {
    const existing = (await db.select().from(schema.user)).find(
      (user) => user.email === email,
    );
    const [user] = existing
      ? [existing]
      : await db
          .insert(schema.user)
          .values({ id, name, email, emailVerified: true })
          .returning();
    await provisionActor(db, user);
  }
  const actors = await db.select().from(schema.actor);
  const toni = actors.find((actor) => actor.handle === "toni");
  const jonas = actors.find((actor) => actor.handle === "jonas");
  assert.ok(toni && jonas, "toni and jonas must exist");
  const ctx = { db, actor: toni, via: "system" as const, now: new Date() };
  const projects = await db.select().from(schema.project);
  if (!projects.some((project) => project.slug === "slack-replay"))
    await callOp(ctx, "project.create", {
      slug: "slack-replay",
      name: "Slack Replay",
      tier: "firma",
    });
  const docs = await db.select().from(schema.doc);
  if (!docs.some((doc) => doc.slug === "urlaub"))
    await callOp(ctx, "doc.create", {
      slug: "urlaub",
      title: "Urlaubsregelung",
      bodyMd:
        "Urlaub trägst du mindestens zwei Wochen vorher in den Teamkalender ein. Brückentage stimmen wir im Montagscall ab.",
    });

  // Transport: challenge and signatures.
  const challenge = JSON.stringify({
    type: "url_verification",
    challenge: "replay-ok",
  });
  assert.equal(
    (await signed("events", challenge, { "x-slack-signature": "v0=00" }))
      .status,
    401,
  );
  const verified = await signed("events", challenge);
  assert.deepEqual(
    [verified.status, verified.json()],
    [200, { challenge: "replay-ok" }],
  );

  // 1. A stranger gets a private hint and no access.
  {
    const ts = slack.say("CREPLAY", "UMAL", "<@UZACK> was ist offen?");
    await event({
      type: "app_mention",
      user: "UMAL",
      channel: "CREPLAY",
      ts,
      text: "<@UZACK> was ist offen?",
    });
    const hint = await waitFor(
      () =>
        slack
          .called("chat.postEphemeral")
          .find((call) => call.args.user === "UMAL"),
      "Hinweis an Fremde",
    );
    console.log(
      `\n▶ Fremde Person erwähnt Zack\n  Zack (privat): ${hint.args.text}`,
    );
    assert.equal(done("CREPLAY", ts).length, 0);
  }

  // 2. What is open for me (DM, the agent view's messages tab).
  {
    const { answer, ts, channel } = await dm("UTONI", "Was steht für mich an?");
    show("DM: eigene Liste", "Was steht für mich an?", answer);
    assert.ok(answer.text);
    if (!live) assert.ok(answer.chunks?.length, "progress was streamed");
    // A Slack retry of the same event does not answer twice.
    await event(
      {
        type: "message",
        channel_type: "im",
        user: "UTONI",
        channel,
        ts,
        text: "Was steht für mich an?",
      },
      { "x-slack-retry-num": "1", "x-slack-retry-reason": "http_timeout" },
    );
    await Bun.sleep(1_500);
    assert.equal(done(channel, ts).length, 1, "retry must not post twice");
  }

  // 3. Explicit instruction: carried out for Toni, undo button, DM to Jonas with buttons.
  const title = `Angebot für Müller ${run} prüfen`;
  {
    const said = `Leg eine Aufgabe für <@UJONAS> an: ${title}`;
    const { answer } = await dm("UTONI", said);
    show("DM: explizite Anweisung", said, answer);
    const created = await taskBy(title);
    assert.equal(created.length, 1, "exactly one task");
    assert.equal(created[0].status, "todo");
    assert.equal(created[0].creatorId, toni.id);
    assert.equal(created[0].assigneeId, jonas.id);
    const history = (await db.select().from(schema.event)).filter(
      (row) => row.entityId === created[0].id && row.op === "task.create",
    );
    assert.equal(history[0].via, "slack");
    assert.equal(history[0].actorId, toni.id);
    assert.ok(buttons(answer).some((button) => button.label === "Rückgängig"));
    const note = await waitFor(
      () =>
        done("UJONAS").find(
          (message) =>
            message.text?.includes(`Z-${created[0].num}`) ||
            JSON.stringify(message.blocks).includes(`t=${created[0].num}`),
        ),
      "DM an Jonas",
      40_000,
    );
    console.log(
      `\n▶ Benachrichtigung an Jonas\n  Zack (DM): ${note.text}\n  Buttons: ${buttons(
        note,
      )
        .map((b) => `[${b.label}]`)
        .join(" ")}`,
    );
    const start = buttons(note).find((button) => button.label === "Starten");
    assert.ok(start);
    await click("UJONAS", start.value, note, "DJONAS");
    await waitFor(
      () =>
        slack
          .called("chat.update")
          .some((call) =>
            JSON.stringify(call.args.blocks).includes("<@UJONAS>"),
          ),
      "Button-Ergebnis",
    );
    assert.equal((await taskBy(title))[0].status, "doing");
  }

  // 4. Thread to drafts, approved with a click; follow-up without a mention.
  {
    const root = slack.say(
      "CREPLAY",
      "UJONAS",
      `Kannst du bitte die Rechnung ${run} an Musterbau schicken?`,
    );
    slack.say("CREPLAY", "UTONI", "Mach ich morgen.", root);
    const { answer } = await mention(
      "CREPLAY",
      "UTONI",
      "mach daraus Aufgaben",
      root,
    );
    show(
      "Thread: Aufgaben daraus machen",
      "@Zack mach daraus Aufgaben",
      answer,
    );
    const draft = buttons(answer).find(
      (button) => button.label === "Übernehmen",
    );
    assert.ok(draft, "a draft with an approve button");
    const drafts = (await db.select().from(schema.task)).filter(
      (task) =>
        task.status === "draft" &&
        task.title.includes(run) &&
        task.title.includes("Rechnung"),
    );
    assert.ok(drafts.length >= 1, "the inferred task is a draft");
    await click("UTONI", draft.value, answer, "CREPLAY");
    await waitFor(
      () =>
        slack.called("chat.update").some((call) => call.args.ts === answer.ts),
      "Entwurf übernommen",
    );
    const after = (await db.select().from(schema.task)).find(
      (task) => task.id === drafts[0].id,
    );
    assert.equal(after?.status, "todo");
    console.log(
      `  Klick [Übernehmen] → Z-${after?.num} ist jetzt ${after?.status}`,
    );

    const said = `setz Z-${after?.num} auf erledigt`;
    const ts = slack.say("CREPLAY", "UTONI", said, root);
    const before = done("CREPLAY", root).length;
    await event({
      type: "message",
      channel_type: "channel",
      user: "UTONI",
      channel: "CREPLAY",
      ts,
      thread_ts: root,
      text: said,
    });
    const follow = await waitFor(
      () => done("CREPLAY", root)[before],
      "Antwort im Thread ohne Erwähnung",
    );
    show("Thread: Folgefrage ohne Erwähnung", said, follow);
    const closed = (await db.select().from(schema.task)).find(
      (task) => task.id === drafts[0].id,
    );
    assert.equal(closed?.status, "done");
  }

  // 5. Trash needs a confirmation from the person who asked.
  {
    const victim = await callOp({ ...ctx, via: "ui" }, "task.create", {
      title: `Alte Notiz ${run}`,
    });
    const said = `wirf Z-${victim.num} in den Papierkorb`;
    const { answer } = await mention("CREPLAY", "UTONI", said);
    show("Papierkorb mit Bestätigung", `@Zack ${said}`, answer);
    const confirm = buttons(answer).find(
      (button) => button.label === "Bestätigen",
    );
    assert.ok(confirm, "confirmation button");
    assert.equal((await taskBy(`Alte Notiz ${run}`))[0].status, "todo");
    await click("UJONAS", confirm.value, answer, "CREPLAY");
    await waitFor(
      () =>
        slack
          .called("chat.postEphemeral")
          .find(
            (call) =>
              call.args.user === "UJONAS" &&
              String(call.args.text).includes("nur die Person"),
          ),
      "Ablehnung für Jonas",
    );
    assert.equal((await taskBy(`Alte Notiz ${run}`))[0].status, "todo");
    await click("UTONI", confirm.value, answer, "CREPLAY");
    await waitFor(
      () =>
        slack
          .called("chat.update")
          .some(
            (call) =>
              call.args.ts === answer.ts &&
              JSON.stringify(call.args.blocks).includes("<@UTONI>"),
          ),
      "Bestätigung",
    );
    assert.equal((await taskBy(`Alte Notiz ${run}`))[0].status, "trash");
    console.log(
      "  Klick Jonas → abgelehnt (privat) · Klick Toni → im Papierkorb",
    );
  }

  // 6. Wiki search and quote.
  {
    const said = "Wie beantrage ich Urlaub? Such im Wiki nach Urlaub";
    const { answer } = await mention("CREPLAY", "UTONI", said);
    show("Wiki-Suche", `@Zack ${said}`, answer);
    assert.ok(/urlaub/i.test(answer.text ?? ""));
  }

  if (!live) {
    // 7. A voice message with Slack's transcription becomes drafts.
    {
      const file = slack.addFile(`F${run}`, "", {
        name: "sprachnachricht.m4a",
        title: "Sprachnachricht",
        mimetype: "audio/mp4",
        transcription: {
          status: "complete",
          preview: {
            content: `Bitte den Server ${run} neu starten.`,
            has_more: false,
          },
        },
      });
      const { answer } = await dm("UTONI", "", {
        files: [file],
        subtype: "file_share",
      });
      show("DM: Sprachnachricht", "(Sprachnachricht)", answer);
      assert.ok(
        buttons(answer).some((button) => button.label === "Übernehmen"),
      );
    }

    // 8. A 429 from Slack: back off, then post once.
    {
      slack.failOnce("chat.postMessage", 429, 1);
      const { answer, channel, ts } = await dm("UTONI", "hallo");
      show("429 von Slack", "hallo", answer);
      assert.equal(done(channel, ts).length, 1);
    }

    // 9. /zack, the message shortcut, link unfurls and App Home.
    {
      const command = new URLSearchParams({
        team_id: team,
        api_app_id: "AREPLAY",
        user_id: "UTONI",
        channel_id: "CREPLAY",
        command: "/zack",
        trigger_id: `1.2.${run}`,
        text: `Replay direkt ${run} prüfen`,
        response_url: `${slack.origin}/response/${run}`,
      });
      assert.equal((await signed("commands", command.toString())).status, 200);
      const reply = await waitFor(
        () => slack.responses.find((item) => item.id === run),
        "/zack-Antwort",
      );
      console.log(
        `\n▶ /zack Replay direkt ${run} prüfen\n  Zack (privat): ${reply.body.text}`,
      );
      assert.match(String(reply.body.text), /^Aufgabe erstellt: /);

      const source = slack.say(
        "CREPLAY",
        "UJONAS",
        `Bitte das Logo ${run} tauschen`,
      );
      await interact({
        type: "message_action",
        callback_id: "zack_task",
        user: { id: "UTONI" },
        trigger_id: `3.4.${run}`,
        channel: { id: "CREPLAY" },
        message: { ts: source, text: `Bitte das Logo ${run} tauschen` },
      });
      const opened = slack.called("views.open").at(-1);
      assert.equal(
        (opened?.args.view as { callback_id?: string } | undefined)
          ?.callback_id,
        "zack_task_modal",
      );
      await interact({
        type: "view_submission",
        user: { id: "UTONI" },
        view: {
          id: `V${run}`,
          callback_id: "zack_task_modal",
          private_metadata: JSON.stringify({ channel: "CREPLAY", ts: source }),
          state: {
            values: {
              title: { v: { value: `Logo ${run} tauschen` } },
              assignee: { v: { selected_option: { value: "jonas" } } },
            },
          },
        },
      });
      await waitFor(
        () =>
          slack
            .called("chat.postEphemeral")
            .find((call) =>
              String(call.args.text).includes(`Logo ${run} tauschen`),
            ),
        "Shortcut-Bestätigung",
      );
      const [fromShortcut] = await taskBy(`Logo ${run} tauschen`);
      assert.equal(fromShortcut.assigneeId, jonas.id);
      console.log(
        `\n▶ Nachricht → „Aufgabe daraus machen“\n  Modal geöffnet, abgeschickt → Z-${fromShortcut.num} für @jonas`,
      );

      const link = `${appUrl.origin}/?t=${fromShortcut.num}`;
      const linkTs = slack.say("CREPLAY", "UTONI", `<${link}>`);
      await event({
        type: "link_shared",
        channel: "CREPLAY",
        user: "UTONI",
        message_ts: linkTs,
        links: [{ domain: appUrl.hostname, url: link }],
        source: "conversations_history",
      });
      const unfurl = await waitFor(
        () =>
          slack.called("chat.unfurl").find((call) => call.args.ts === linkTs),
        "Unfurl",
      );
      console.log(
        `\n▶ Link geteilt\n  Karte: ${JSON.stringify((unfurl.args.unfurls as Record<string, { blocks: { text: { text: string } }[] }>)[link].blocks[0].text.text)}`,
      );

      await event({
        type: "app_home_opened",
        user: "UTONI",
        channel: "DTONI",
        tab: "home",
      });
      const home = await waitFor(
        () =>
          slack
            .called("views.publish")
            .find((call) => call.args.user_id === "UTONI"),
        "App Home",
      );
      const homeText = JSON.stringify(home.args.view);
      assert.match(homeText, /Heute/);
      console.log(
        "\n▶ App Home geöffnet\n  views.publish mit „Heute“, Posteingang und Morgen-Übersicht",
      );
    }
  }

  const calls = slack.calls.reduce<Record<string, number>>((count, call) => {
    count[call.method] = (count[call.method] ?? 0) + 1;
    return count;
  }, {});
  console.log(`\nSlack-API-Aufrufe: ${JSON.stringify(calls)}`);
  console.log(`Slack-Replay bestanden${live ? " (echtes Modell)" : ""}.`);
} finally {
  await connection.close();
  await slack.close();
}
