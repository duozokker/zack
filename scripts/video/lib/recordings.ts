/**
 * Screen recordings of the real Zack web app on current main.
 *
 * Every recording runs against Toni Hartwig's fictional demo workspace
 * (`toni@example.test`, `jonas@example.test`, `mara@example.test`,
 * `lea@example.test`, agents `claude-toni`, `codex-jonas`, `ops-mara`,
 * projects Farnquadrat, Glutbogen, Tonregal, Flockentakt).
 *
 * Recordings emit frame-accurate Earshot sound cues via `env.cue(name)` at
 * the exact moment clicks land or answers arrive.
 */
import { SQL } from "bun";
import { bearer, type Client, op, signIn } from "./api.ts";
import {
  glideAndClick,
  glideTo,
  installCursor,
  showPluginTerminalOverlay,
  smoothScroll,
} from "./cursor.ts";
import { resetInteractiveDemoState } from "./server.ts";
import type { CueName } from "./sound.ts";

export type RecordingEnv = {
  // biome-ignore lint/suspicious/noExplicitAny: playwright Page
  page: any;
  baseUrl: string;
  databaseUrl: string;
  otp: string;
  isMobile: boolean;
  /** Language of this render; sets `?lang=` and actor language. */
  lang: "en" | "de";
  /** Planned duration of this scene in seconds (includes any stretch for voice). */
  sec: number;
  demoOrigin: string;
  // biome-ignore lint/suspicious/noExplicitAny: scene.data
  data: Record<string, any>;
  /** Scratch space shared between `open` and `act`. */
  // biome-ignore lint/suspicious/noExplicitAny: per-recording state
  state: Record<string, any>;
  /** Shared by every shot and terminal beat of one format's take. */
  // biome-ignore lint/suspicious/noExplicitAny: per-take fixtures
  take: Record<string, any>;
  sessions: Map<string, Promise<Client>>;
  /** Emits an Earshot SFX cue at the current moment inside `act()`. */
  cue: (name: CueName, gainDb?: number) => Promise<void>;
  cutTo: (prepare: () => Promise<void>) => Promise<void>;
};

export type Recording = {
  /** Who is signed in; default is Toni Hartwig (`toni@example.test`). */
  as?: string;
  /** What it shows, for `docs/VIDEO.md` and `--list`. */
  shows: string;
  open: (env: RecordingEnv) => Promise<void>;
  act: (env: RecordingEnv) => Promise<void>;
};

async function ready(env: RecordingEnv, path: string) {
  await env.page.goto(`${env.baseUrl}${path}`, {
    waitUntil: "domcontentloaded",
    timeout: 120_000,
  });
  await env.page.evaluate(() => document.fonts.ready);
  // Wait for React client hydration before filming so first-visit clicks always work.
  await env.page
    .waitForFunction(
      () => {
        const nodes = document.querySelectorAll("button, a, input, main");
        for (const el of nodes) {
          if (
            Object.keys(el).some(
              (k) =>
                k.startsWith("__reactProps") || k.startsWith("__reactFiber"),
            )
          ) {
            return true;
          }
        }
        return false;
      },
      undefined,
      { timeout: 15_000 },
    )
    .catch(() => undefined);
}

/** Desktop positions are given in 1920×1080 frame pixels. */
const cursorAt = (env: RecordingEnv, desktop: [number, number]) =>
  installCursor(
    env.page,
    env.isMobile ? 280 : desktop[0] / DESKTOP_ZOOM,
    env.isMobile ? 540 : desktop[1] / DESKTOP_ZOOM,
  );

/**
 * The desktop app is recorded at 1440×810 CSS pixels with a 4/3 device scale,
 * so the 1920×1080 frame shows the interface a third larger and readable.
 */
export const DESKTOP_ZOOM = 4 / 3;

/** Scrubs localhost origins and any live token/pairing-code strings from DOM (and watches for React re-renders). */
async function sanitizeScreen(env: RecordingEnv) {
  await env.page.evaluate(
    ({ from, to }: { from: string; to: string }) => {
      const scrub = (s: string) =>
        s
          .replaceAll(from, to)
          .replace(/https?:\/\/localhost:\d+/g, to)
          .replace(/https?:\/\/127\.0\.0\.1:\d+/g, to)
          .replace(/\bzk_[A-Za-z0-9_-]{12,}\b/g, "zk_demo_redacted");
      const cleanTree = (root: Node) => {
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        let node = walker.nextNode();
        while (node) {
          const val = node.nodeValue;
          if (val) {
            const next = scrub(val);
            if (next !== val) node.nodeValue = next;
          }
          node = walker.nextNode();
        }
      };
      cleanTree(document.body);
      const w = window as unknown as { __zackSanitizer?: MutationObserver };
      w.__zackSanitizer?.disconnect();
      const obs = new MutationObserver(() => cleanTree(document.body));
      obs.observe(document.body, {
        subtree: true,
        childList: true,
        characterData: true,
      });
      w.__zackSanitizer = obs;
    },
    { from: env.baseUrl, to: env.demoOrigin },
  );
}

// --- Session & API helpers ---------------------------------------------------

function session(env: RecordingEnv, email: string) {
  const sessions = env.sessions;
  let client = sessions.get(email);
  if (!client) {
    client = signIn(env.baseUrl, email, env.otp);
    sessions.set(email, client);
  }
  return client;
}

async function agentClient(owner: Client, agent: string) {
  const { token } = await op(owner, "token.create", {
    name: "video-fixture",
    actor: agent,
  });
  const client = bearer(owner.base, token);
  await op(client, "me"); // marks connected for handoff routing
  return client;
}

// --- Handoff demo data (Jonas's agent -> Mara's ops agent) -------------------

const HANDOFF = {
  requester: { email: "jonas@example.test", agent: "codex-jonas" },
  target: { email: "mara@example.test", agent: "ops-mara" },
  text: {
    en: {
      need: "Staging error log for the Farnquadrat import",
      why: "The import fails on staging and I can't read the server logs.",
      done: "Log lines around the failing row.",
      result: "Row 4812 has an empty scene id. The import stops there.",
      evidence: "Staging import log, 14:02 to 14:05",
    },
    de: {
      need: "Staging-Fehlerlog für den Farnquadrat-Import",
      why: "Der Import scheitert auf Staging und ich kann die Server-Logs nicht lesen.",
      done: "Logzeilen rund um die fehlerhafte Zeile.",
      result: "Zeile 4812 hat keine Szenen-ID. Dort bricht der Import ab.",
      evidence: "Staging-Importlog, 14:02 bis 14:05",
    },
  },
};

/**
 * Removes the audit events earlier takes of the handoff fixture wrote (the
 * agents' handoff and delivery, the owner's decision), also for requests a
 * later shot already replaced: Recent Agent Work reads them, not the requests.
 */
async function clearHandoffEvents(env: RecordingEnv) {
  const sql = new SQL(env.databaseUrl);
  try {
    const agents = [HANDOFF.requester.agent, HANDOFF.target.agent];
    await sql`delete from event where entity = 'request' and entity_id in (select e.entity_id from event e join actor a on a.id = e.actor_id where a.handle in ${sql(agents)} and e.op in ('request.handoff', 'request.deliver'))`;
  } finally {
    await sql.close();
  }
}

async function freshHandoff(
  env: RecordingEnv,
  steps: { decide?: boolean; deliver?: boolean } = {},
) {
  const sql = new SQL(env.databaseUrl);
  try {
    const agent = HANDOFF.requester.agent;
    await sql`delete from inbox_item where request_id in (select r.id from request r join actor a on a.id = r.requester_id where a.handle = ${agent} and r.handoff is not null)`;
    await sql`delete from request_secret where request_id in (select r.id from request r join actor a on a.id = r.requester_id where a.handle = ${agent} and r.handoff is not null)`;
    await sql`delete from request where requester_id in (select id from actor where handle = ${agent}) and handoff is not null`;
    await sql`delete from api_token where name = 'video-fixture'`;
  } finally {
    await sql.close();
  }
  const jonas = await session(env, HANDOFF.requester.email);
  const mara = await session(env, HANDOFF.target.email);
  const opsAgent = await agentClient(mara, HANDOFF.target.agent);
  const builder = await agentClient(jonas, HANDOFF.requester.agent);
  const row = await op(builder, "request.handoff", {
    need: HANDOFF.text[env.lang].need,
    why: HANDOFF.text[env.lang].why,
    done: HANDOFF.text[env.lang].done,
    form: "text",
    target: HANDOFF.target.agent,
    deadline: new Date(Date.now() + 86_400_000).toISOString(),
  });
  const deliver = () =>
    op(opsAgent, "request.deliver", {
      id: row.id,
      result: HANDOFF.text[env.lang].result,
      evidence: HANDOFF.text[env.lang].evidence,
    });
  if (steps.decide)
    await op(mara, "request.decide", { id: row.id, decision: "once" });
  if (steps.deliver) await deliver();
  return { id: row.id as string, deliver };
}

// --- Blocker question demo data (Toni's agent -> Toni) ---------------------

const ASK = {
  agent: "claude-toni",
  email: "toni@example.test",
  de: {
    activity: "Ich baue den Lichttest für Flimmerhut.",
    blocker: "Ich weiß nicht, ob der Test das Saalpult steuern darf.",
    question: "Darf der Lichttest das Saalpult steuern?",
    options: ["Ja, ans Saalpult", "Nur am Probepult", "Erst nach dem Termin"],
    recommended: "Nur am Probepult",
    reason: "So bleibt das Saallicht während der Probe aus.",
    fallback: "Ich nutze das Probepult.",
  },
  en: {
    activity: "I'm building the lighting test for Flimmerhut Theatre.",
    blocker: "I don't know whether the test may send live cues.",
    question: "May the lighting test send cues to the house desk?",
    options: [
      "Yes, use the house desk",
      "Only to the rehearsal desk",
      "Not before the meeting",
    ],
    recommended: "Only to the rehearsal desk",
    reason: "The house stays dark while we test the cues.",
    fallback: "I'll use the rehearsal desk.",
  },
};

async function freshAsk(env: RecordingEnv) {
  const sql = new SQL(env.databaseUrl);
  try {
    const texts = [ASK.de.question, ASK.en.question];
    await sql`delete from inbox_item where request_id in (select id from request where question->>'question' in ${sql(texts)})`;
    await sql`delete from request where question->>'question' in ${sql(texts)}`;
  } finally {
    await sql.close();
  }
  const toni = await session(env, ASK.email);
  const agent = await agentClient(toni, ASK.agent);
  const row = await op(agent, "request.ask", {
    ...ASK[env.lang],
    deadline: new Date(Date.now() + 86_400_000).toISOString(),
  });
  return { id: row.id as string, agent };
}

/**
 * The take's blocker question, made once per format by whichever comes first:
 * the terminal beat that prints its id, or the Inbox card that answers it.
 */
function takeAsk(env: RecordingEnv) {
  env.take.ask ??= freshAsk(env);
  return env.take.ask as ReturnType<typeof freshAsk>;
}

/** A terminal beat's `{ask}` becomes the id of the request the take films. */
export async function withTakeIds<T>(data: T, env: RecordingEnv): Promise<T> {
  const text = JSON.stringify(data ?? null);
  if (!text.includes("{ask}")) return data;
  const { id } = await takeAsk(env);
  return JSON.parse(text.replaceAll("{ask}", id));
}

// --- Key store approval demo data (ops-mara -> Mara owns farnquadrat-staging)

const KEY_REQ = {
  requester: { email: "mara@example.test", agent: "ops-mara" },
  ownerEmail: "mara@example.test",
  keyRef: "farnquadrat-staging/STAGING_API_KEY",
  reason: {
    de: "Lichttest für Flimmerhut einmalig auf Staging gegenprüfen.",
    en: "Run the Flimmerhut Theatre lighting integration test once on staging.",
  },
};

/** Removes the demo key's leases and requests a previous take left behind. */
async function clearKeyRequests(env: RecordingEnv) {
  const sql = new SQL(env.databaseUrl);
  try {
    await sql`delete from key_lease where bundle_id in (select id from key_bundle where name = 'farnquadrat-staging')`;
    await sql`delete from inbox_item where request_id in (select id from request where approval->>'target' like '%farnquadrat-staging%')`;
    await sql`delete from request where approval->>'target' like '%farnquadrat-staging%'`;
  } finally {
    await sql.close();
  }
}

async function freshKeyRequest(env: RecordingEnv) {
  await clearKeyRequests(env);
  const mara = await session(env, KEY_REQ.requester.email);
  const agent = await agentClient(mara, KEY_REQ.requester.agent);
  const res = await op(agent, "key.request", {
    name: KEY_REQ.keyRef,
    reason: KEY_REQ.reason[env.lang],
    minutes: 30,
  });
  const reqId = (res.items?.[0]?.reviewId ??
    res.requestId ??
    res.requests?.[0]?.requestId) as string | undefined;
  if (!reqId) {
    throw new Error(
      `key.request did not return a reviewId: ${JSON.stringify(res)}`,
    );
  }
  return { id: reqId };
}

// --- Meeting proposals lookup ------------------------------------------------

async function findSeededMeetingId(env: RecordingEnv): Promise<string | null> {
  const sql = new SQL(env.databaseUrl);
  try {
    const rows = await sql`
      select id from meeting where title = ${env.lang === "de" ? "Farnquadrat-Wochenrunde" : "Weekly Farnquadrat Sync"} order by created_at desc limit 1
    `;
    return (rows[0]?.id as string | undefined) ?? null;
  } finally {
    await sql.close();
  }
}

async function resetMeetingProposals(env: RecordingEnv, meetingId: string) {
  const sql = new SQL(env.databaseUrl);
  try {
    await sql`
      delete from task where id in (
        select task_id from meeting_proposal where meeting_id = ${meetingId} and task_id is not null
      )
    `;
    await sql`
      update meeting_proposal
      set state = 'open', decided_at = null, task_id = null
      where meeting_id = ${meetingId}
    `;
  } catch {
    // Best-effort reset if table differs.
  } finally {
    await sql.close();
  }
}

// --- Registry ----------------------------------------------------------------

export const RECORDINGS: Record<string, Recording> = {
  connect: {
    shows:
      "Agents page: click 'Copy prompt' (no token copying); a terminal slides in, pastes the prompt and shows what zack connect prints, down to the zack prime brief.",
    async open(env) {
      await ready(env, "/agents");
      await env.page.waitForTimeout(350);
      await sanitizeScreen(env);
      env.state.copy = env.page
        .getByRole("button", { name: /Prompt kopieren|Copy prompt/i })
        .first();
      await env.state.copy.waitFor();
      await cursorAt(env, [1380, 620]);
    },
    async act(env) {
      await env.page.waitForTimeout(env.sec > 7.5 ? 600 : 350);
      await glideAndClick(
        env.page,
        env.state.copy,
        env.sec > 7.5 ? 900 : 720,
        180,
        () => env.cue("ui_copy"),
      );
      await sanitizeScreen(env);
      await env.page.waitForTimeout(420);
      const stepsCount = Math.max(1, env.data.terminal?.steps?.length ?? 4);
      const stepIntervalMs = Math.round(
        Math.max(620, ((env.sec - 3.6) * 1000) / stepsCount),
      );
      await showPluginTerminalOverlay(
        env.page,
        env.data.terminal,
        env.isMobile,
        () => env.cue("ui_success"),
        stepIntervalMs,
      );
    },
  },

  "handover-stand": {
    shows:
      "Heute (/) -> opens the active Farnquadrat lighting task showing its structured Stand (Ziel/Goal, Erledigt/Done, Nächster Schritt/Next, Wo/Where) handed from claude-toni to Toni.",
    async open(env) {
      await ready(env, "/");
      await env.page.waitForTimeout(450);
      const taskRow = env.page
        .locator("[data-row-open]:visible", {
          hasText: /live schalt|Enable lighting test/i,
        })
        .first();
      await taskRow.waitFor({ timeout: 20_000 });
      await taskRow.scrollIntoViewIfNeeded().catch(() => undefined);
      // Ensure React has hydrated this exact row button before recording starts.
      await env.page
        .waitForFunction(
          () => {
            const btn = document.querySelector("[data-row-open]");
            return (
              !!btn &&
              Object.keys(btn).some((k) => k.startsWith("__reactProps"))
            );
          },
          { timeout: 15_000 },
        )
        .catch(() => undefined);
      env.state.taskRow = taskRow;
      await cursorAt(env, [1180, 520]);
    },
    async act(env) {
      const { page } = env;
      await page.waitForTimeout(env.sec > 7.5 ? 700 : 450);
      await glideAndClick(
        page,
        env.state.taskRow,
        env.sec > 7.5 ? 900 : 650,
        180,
        () => env.cue("ui_press"),
      );
      const panel = page
        .locator('[role="dialog"], [data-slot="sheet"], aside')
        .filter({
          hasText: /Pultsperre|Cue routing is ready|Stand/i,
        })
        .first();
      const opened = await panel
        .waitFor({ state: "visible", timeout: 1400 })
        .then(() => true)
        .catch(() => false);
      if (!opened) {
        await env.state.taskRow.click().catch(() => undefined);
        await panel
          .waitFor({ state: "visible", timeout: 4000 })
          .catch(() => undefined);
      }
      await page.waitForTimeout(900);
      const scrollDur = Math.round(Math.max(1800, (env.sec - 4.0) * 1000));
      await page.evaluate((dur: number) => {
        return new Promise<void>((resolve) => {
          const dialog = document.querySelector('[role="dialog"]');
          const scroller = dialog?.querySelector(".overflow-y-auto") ?? dialog;
          if (!scroller) {
            resolve();
            return;
          }
          const startTop = scroller.scrollTop;
          const endTop = Math.min(
            Math.max(0, scroller.scrollHeight - scroller.clientHeight),
            startTop + 260,
          );
          const t0 = performance.now();
          const ease = (p: number) =>
            p < 0.5 ? 4 * p * p * p : 1 - (-2 * p + 2) ** 3 / 2;
          function step(now: number) {
            const raw = Math.min(1, (now - t0) / Math.max(16, dur));
            scroller.scrollTop = startTop + (endTop - startTop) * ease(raw);
            if (raw < 1) requestAnimationFrame(step);
            else resolve();
          }
          requestAnimationFrame(step);
        });
      }, scrollDur);
      if (env.sec > 7.5) {
        const stand = panel.getByText(/Nächster Schritt|Next/i).first();
        const box = await stand.boundingBox().catch(() => null);
        if (box) await glideTo(page, box.x + box.width * 0.5, box.y + 12, 850);
      }
    },
  },

  "handoff-approve": {
    as: HANDOFF.target.email,
    shows:
      "Mara's Inbox card: codex-jonas asks ops-mara for staging import logs; one tap allows it once, ops-mara delivers result & evidence right on the card.",
    async open(env) {
      // The other format's take left its handoff in Recent Agent Work.
      await clearHandoffEvents(env);
      const { id, deliver } = await freshHandoff(env);
      env.state.id = id;
      env.state.deliver = deliver;
      await ready(env, `/inbox?r=${id}`);
      env.state.allow = env.page
        .getByRole("button", { name: /Einmal erlauben|Allow once/i })
        .first();
      await env.state.allow.waitFor({ timeout: 10_000 });
      await env.state.allow.scrollIntoViewIfNeeded().catch(() => undefined);
      await env.page.waitForTimeout(300);
      await cursorAt(env, [1320, 760]);
    },
    async act(env) {
      const { page } = env;
      const baseHold = env.data.holdBeforeTap ?? 1800;
      const holdMs = Math.min(800, baseHold);
      await page.waitForTimeout(holdMs);
      let decision: Promise<unknown> | undefined;
      await glideAndClick(
        page,
        env.state.allow,
        Math.max(650, (env.sec - 4.8) * 1000),
        180,
        async () => {
          await env.cue("ui_clear");
          decision = page.waitForResponse(
            (r: { url: () => string; ok: () => boolean }) =>
              r.url().endsWith("/api/v1/op/request.decide") && r.ok(),
            { timeout: 15000 },
          );
          // Attach a handler immediately, even if a slow click has yet to resolve.
          void decision?.catch(() => undefined);
        },
      );
      await page.waitForTimeout(300);
      const answer = page.getByText(/Zeile 4812|Row 4812/i).first();
      await env.cutTo(async () => {
        await decision;
        await env.state.deliver();
        await ready(env, `/inbox?r=${env.state.id}`);
        await answer.waitFor({ state: "visible", timeout: 20000 });
        await cursorAt(env, [1320, 760]);
      });
      await env.cue("arrive");
      const box = await answer.boundingBox();
      if (box)
        await glideTo(
          page,
          box.x + Math.min(220, box.width * 0.4),
          box.y + 16,
          1100,
        );
    },
  },

  "handoff-log": {
    as: HANDOFF.target.email,
    shows:
      "Agents page, 'Übergaben' section: the completed handoff from codex-jonas to ops-mara with its result and evidence.",
    async open(env) {
      await freshHandoff(env, { decide: true, deliver: true });
      await ready(env, "/agents");
      await sanitizeScreen(env);
      await env.page
        .locator('section[aria-labelledby="agent-work"] li')
        .first()
        .waitFor({ timeout: 10_000 });
      const top = await env.page.evaluate(() => {
        const el =
          document.getElementById("agent-handoffs") ??
          document.getElementById("agent-work");
        return el ? el.getBoundingClientRect().top : 400;
      });
      await smoothScroll(
        env.page,
        Math.max(0, top - (env.isMobile ? 220 : 240)),
        16,
      );
      await env.page.waitForTimeout(300);
      await cursorAt(env, [1320, 420]);
    },
    async act(env) {
      const { page } = env;
      await page.waitForTimeout(500);
      const scrollDur = Math.round(Math.max(1500, (env.sec - 2.3) * 1000));
      await smoothScroll(page, env.isMobile ? 210 : 220, scrollDur);
      const row = page
        .getByText(/Farnquadrat-Import|Farnquadrat import/i)
        .first();
      const box = await row.boundingBox().catch(() => null);
      if (box)
        await glideTo(
          page,
          box.x + box.width * 0.5,
          box.y + 18,
          env.sec > 5.0 ? 1050 : 700,
        );
    },
  },

  "ask-answer": {
    shows:
      "Toni's Inbox card for a blocker from claude-toni (three options, one recommended); one click answers it and wakes the agent.",
    async open(env) {
      const { id } = await takeAsk(env);
      await ready(env, `/inbox?r=${id}`);
      env.state.choice = env.page
        .getByRole("button", { name: new RegExp(ASK[env.lang].recommended) })
        .first();
      await env.state.choice.waitFor({ timeout: 10_000 });
      await env.page.waitForTimeout(300);
      await cursorAt(env, [1320, 760]);
    },
    async act(env) {
      const { page } = env;
      await page.waitForTimeout(env.data.holdBeforeTap ?? 2200);
      await glideAndClick(page, env.state.choice, 680, 180, () =>
        env.cue("ui_clear"),
      );
      await page
        .getByText(/Antwort ·|Answer ·/)
        .first()
        .waitFor({ timeout: 4000 })
        .catch(() => undefined);
    },
  },

  "keys-store": {
    as: KEY_REQ.ownerEmail,
    shows:
      "Key store (/schluessel): encrypted collections (farnquadrat-staging, tonregal-ci), search filter, variable names without values ever shown.",
    async open(env) {
      // The other format's take approved the key: its live lease would show
      // as "1 active approval".
      await clearKeyRequests(env);
      await ready(env, "/schluessel");
      await env.page
        .getByText(/farnquadrat-staging/i)
        .first()
        .waitFor({ timeout: 10_000 });
      await env.page.waitForTimeout(350);
      await cursorAt(env, [1280, 440]);
    },
    async act(env) {
      const { page } = env;
      await page.waitForTimeout(env.sec > 5.5 ? 950 : 750);
      const search = page.locator('input[type="search"]:visible').first();
      if (await search.isVisible().catch(() => false)) {
        await glideAndClick(page, search, env.sec > 5.5 ? 850 : 600, 160, () =>
          env.cue("ui_press"),
        );
        await page.keyboard.type("staging", {
          delay: env.sec > 5.5 ? 110 : 70,
        });
        await page.waitForTimeout(650);
        if (env.sec > 5.5) {
          const card = page.getByText(/farnquadrat-staging/i).first();
          const box = await card.boundingBox().catch(() => null);
          if (box)
            await glideTo(
              page,
              box.x + Math.min(260, box.width * 0.5),
              box.y + 42,
              1100,
            );
          await smoothScroll(
            page,
            120,
            Math.round(Math.max(1200, (env.sec - 5.2) * 1000)),
          );
        }
      } else {
        await smoothScroll(
          page,
          180,
          Math.round(Math.max(1400, (env.sec - 1.5) * 1000)),
        );
      }
    },
  },

  "keys-approve": {
    as: KEY_REQ.ownerEmail,
    shows:
      "Mara's Inbox card for a live key request (her agent ops-mara asks for farnquadrat-staging/STAGING_API_KEY); one tap releases it into the process without anyone seeing the value, then the card shows it as approved.",
    async open(env) {
      const { id } = await freshKeyRequest(env);
      await ready(env, `/inbox?r=${id}`);
      env.state.approve = env.page
        .getByRole("button", { name: /Freigeben|Approve|Erlauben|Allow/i })
        .first();
      await env.state.approve.waitFor({ timeout: 10_000 });
      await env.page.waitForTimeout(350);
      await cursorAt(env, [1320, 760]);
    },
    async act(env) {
      const { page } = env;
      const baseHold = env.data.holdBeforeTap ?? 1200;
      const holdMs = Math.min(800, baseHold);
      await page.waitForTimeout(holdMs);
      // English stretches this shot for its narration: a calm glide, capped
      // so the approved card that follows stays readable.
      const en = env.lang === "en";
      await glideAndClick(
        page,
        env.state.approve,
        en
          ? Math.min(2400, Math.max(650, (env.sec - 3.6) * 1000))
          : Math.max(650, (env.sec - 2.4) * 1000),
        180,
        () => env.cue("ui_clear"),
      );
      if (!en) return page.waitForTimeout(1400);
      // Let the card leave, then cut past the round trip to the settled card
      // ("Approved", answered by Mara) that takes its place.
      await page.waitForTimeout(450);
      await env.cutTo(() =>
        page
          .getByRole("button", { name: /Back to the stack/i })
          .first()
          .waitFor({ timeout: 20000 }),
      );
    },
  },

  "meeting-proposals": {
    shows:
      "Meeting detail (/meetings/<id>): Weekly Farnquadrat Sync with decisions, verbatim quotes, and extracted task proposals accepted with one click.",
    async open(env) {
      const meetingId = await findSeededMeetingId(env);
      if (meetingId) {
        await resetMeetingProposals(env, meetingId);
        await ready(env, `/meetings/${meetingId}`);
        await env.page
          .getByText(/Weekly Farnquadrat Sync|Farnquadrat-Wochenrunde/i)
          .first()
          .waitFor({ timeout: 25_000 });
        env.state.mode = "meeting";
      } else {
        await resetInteractiveDemoState(env.databaseUrl, { draftFirst: true });
        await ready(env, "/inbox");
        await env.page
          .locator("h2:visible", { hasText: /Flimmerhut/i })
          .first()
          .waitFor({ timeout: 10_000 });
        env.state.mode = "draft";
      }
      await env.page.waitForTimeout(350);
      await cursorAt(env, [1320, 620]);
    },
    async act(env) {
      const { page } = env;
      await page.waitForTimeout(1000);
      if (env.state.mode === "meeting") {
        await smoothScroll(page, env.isMobile ? 260 : 220, 900);
        const accept = page
          .getByRole("button", { name: /Annehmen|Übernehmen|Accept|Approve/i })
          .first();
        if (await accept.isVisible().catch(() => false)) {
          await glideAndClick(page, accept, 650, 160, () =>
            env.cue("ui_complete"),
          );
        }
        await page.waitForTimeout(1200);
      } else {
        const approve = page
          .locator(
            'button:visible[title^="Freigeben"], button:visible[title^="Approve"]',
          )
          .first();
        await glideAndClick(page, approve, 720, 180, () =>
          env.cue("ui_complete"),
        );
        await page.waitForTimeout(1500);
        await resetInteractiveDemoState(env.databaseUrl);
      }
    },
  },

  "draft-approve": {
    shows:
      "Inbox: the meeting draft leads the stack; one click approves it into a real task.",
    async open(env) {
      await resetInteractiveDemoState(env.databaseUrl, { draftFirst: true });
      await ready(env, "/inbox");
      await env.page
        .locator("h2:visible", { hasText: /Flimmerhut/i })
        .first()
        .waitFor({ timeout: 10_000 });
      await env.page.waitForTimeout(350);
      await cursorAt(env, [1340, 690]);
    },
    async act(env) {
      const { page } = env;
      await page.waitForTimeout(1250);
      const approve = page
        .locator(
          'button:visible[title^="Freigeben"], button:visible[title^="Approve"]',
        )
        .first();
      await glideAndClick(page, approve, 740, 180, () =>
        env.cue("ui_complete"),
      );
      await page.waitForTimeout(1800);
      await resetInteractiveDemoState(env.databaseUrl);
    },
  },

  "wiki-search": {
    shows:
      "Wiki (/wiki): instant search finds the Farnquadrat architecture runbook, opens it, and scrolls to the live Mermaid diagram and agent guardrails.",
    async open(env) {
      // Pre-warm Mermaid chunk so clicking the search result renders the SVG instantaneously.
      const slug =
        env.lang === "de"
          ? "farnquadrat-architektur"
          : "farnquadrat-architecture";
      await ready(env, `/wiki/${slug}`);
      await env.page
        .locator(".wiki-diagram svg")
        .first()
        .waitFor({ timeout: 15_000 })
        .catch(() => undefined);
      await ready(env, "/wiki");
      await env.page.waitForTimeout(350);
      await cursorAt(env, [1200, 420]);
    },
    async act(env) {
      const { page } = env;
      const search = page.locator('input[type="search"]:visible').first();
      await page.waitForTimeout(350);
      if (await search.isVisible().catch(() => false)) {
        await glideAndClick(page, search, 520, 120, () => env.cue("ui_press"));
        await search.focus();
        await page.waitForTimeout(100);
        await page.keyboard.type("Farn", { delay: 65 });
        await page.waitForTimeout(450);
        const hit = page.locator("a[data-result]:visible").first();
        await hit.waitFor({ timeout: 4000 }).catch(() => undefined);
        if (await hit.isVisible().catch(() => false)) {
          await glideAndClick(page, hit, 520, 140, () => env.cue("ui_press"));
        }
      } else {
        const slug =
          env.lang === "de"
            ? "farnquadrat-architektur"
            : "farnquadrat-architecture";
        await ready(env, `/wiki/${slug}`);
      }
      const diagram = () =>
        page
          .locator(".wiki-diagram svg")
          .first()
          .waitFor({ timeout: 8000 })
          .catch(() => undefined);
      // English: even pre-warmed, Mermaid can take a moment on a busy
      // machine, so cut past it and "Rendering diagram …" is never on screen.
      await (env.lang === "en" ? env.cutTo(diagram) : diagram());
      await page.waitForTimeout(550);
      await smoothScroll(
        page,
        env.isMobile ? 360 : 320,
        Math.round(Math.max(1600, (env.sec - 4.3) * 1000)),
      );
    },
  },

  wiki: {
    shows:
      "Wiki page 'Farnquadrat Architecture' with live Mermaid flow diagram and agent guardrails.",
    async open(env) {
      const slug =
        env.lang === "de"
          ? "farnquadrat-architektur"
          : "farnquadrat-architecture";
      await ready(env, `/wiki/${slug}`);
      await env.page
        .locator(".wiki-diagram svg")
        .first()
        .waitFor({ timeout: 15_000 })
        .catch(() => undefined);
      await env.page.waitForTimeout(450);
      await cursorAt(env, [1360, 520]);
    },
    async act(env) {
      await env.page.waitForTimeout(600);
      await smoothScroll(env.page, env.isMobile ? 460 : 380, 2000);
    },
  },

  team: {
    shows:
      "Team page: Toni Hartwig, Jonas Weber, Mara Lindqvist, Lea Sommer and their agents.",
    async open(env) {
      await ready(env, "/team");
      await env.page
        .locator("text=Toni Hartwig >> visible=true")
        .first()
        .waitFor({ timeout: 10_000 });
      await env.page.waitForTimeout(400);
      await cursorAt(env, [1320, 420]);
    },
    async act(env) {
      await env.page.waitForTimeout(800);
      await smoothScroll(env.page, env.isMobile ? 480 : 400, 2400);
    },
  },
};
