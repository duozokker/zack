import { type Db, type Extractor, isAreaOn, schema } from "@zack/core";
import { createAgentModel, createAuthorizer } from "@zack/core/agent";
import { t } from "@zack/i18n";
import { and, eq, lte, sql } from "drizzle-orm";
import { handleAction, handleSubmit, respond } from "./actions";
import { mrkdwnTask } from "./blocks";
import { SlackApiError, slackClient } from "./client";
import type { SlackConfig } from "./config";
import {
  type ExtractedPayload,
  failTurn,
  type Job,
  type Runtime,
  runExtracted,
  runTurn,
  type SlackDeps,
  type TurnPayload,
} from "./conversation";
import {
  pruneSlackReceipts,
  recordSlackProblem,
  recordSlackReply,
  slackFailureReason,
} from "./health";
import {
  type HuddlePayload,
  type HuddleSharePayload,
  runHuddle,
  runHuddleShare,
} from "./huddles";
import {
  createUserLookup,
  languageOfSlackUser,
  slackLanguage,
  unmappedHint,
} from "./identity";
import {
  publishHome,
  runDigest,
  runNotify,
  runUnfurl,
  scanDigests,
  scanNotifications,
} from "./notify";
import { once, RetryLater } from "./outbox";
import { replayAuthorizer, replayModel } from "./replay-model";
import { slackTask } from "./task";
import {
  handleThreadReply,
  hasEarlierCardReply,
  notificationThread,
} from "./thread-replies";

const jobs = schema.slackJob;
const maxAttempts = 4;
// The notice that results were lost outlasts a Slack outage: about a day.
const noticeAttempts = 30;
const concurrency = 4;

function replayMode(config: SlackConfig) {
  return (
    process.env.NODE_ENV !== "production" &&
    process.env.ZACK_SLACK_REPLAY === "1" &&
    new URL(config.baseUrl).hostname === "127.0.0.1"
  );
}

/** Replay stand-in: every line asking for something ("bitte …") becomes a draft. */
function replayExtractor(): Extractor {
  return {
    async extract(input) {
      const asks = input.source.text
        .split(/\r?\n/)
        .map((line) => line.replace(/^\[[^\]]*\]\s*[^:]+:\s*/, "").trim())
        .filter((line) => /\bbitte\b/i.test(line))
        .slice(0, 3);
      return {
        tasks: asks.map((line) => ({
          title: Array.from(
            line.replace(/\bbitte\b\s*/i, "").replace(/[.!]+$/, ""),
          )
            .slice(0, 80)
            .join("")
            .replace(/^./, (first) => first.toUpperCase()),
          evidence: line.slice(0, 180),
          project: "slack-replay",
        })),
        timeline: asks.length
          ? [
              {
                // Local replay stand-in only, never in production.
                title: "Slack-Thread ausgewertet", // i18n-ignore
                kind: "slack" as const,
                project: "slack-replay",
                evidence: asks[0].slice(0, 180),
              },
            ]
          : [],
      };
    },
  };
}

let deps: SlackDeps | undefined;
export function slackDeps(config: SlackConfig, db: Db): SlackDeps {
  if (deps) return deps;
  const replay = replayMode(config);
  // Replay runs use the real model when a key is present, else a scripted one.
  deps = {
    model: createAgentModel(db) ?? (replay ? replayModel() : undefined),
    extractor:
      replay && !process.env.ANTHROPIC_API_KEY ? replayExtractor() : undefined,
    authorizer:
      createAuthorizer(db) ?? (replay ? replayAuthorizer() : undefined),
  };
  return deps;
}
export function setSlackDeps(next: SlackDeps | undefined) {
  deps = next;
}

async function runCommand(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  payload: Record<string, string>,
) {
  const client = slackClient(config);
  const lookup = createUserLookup(runtime.db, client, config, payload.team);
  const reply = async (text: string) => {
    await once(runtime.db, `command:${job.id}`, payload.channel, async () => {
      if (payload.responseUrl)
        await respond(payload.responseUrl, {
          response_type: "ephemeral",
          text,
        });
      else
        await client.ephemeral({
          channel: payload.channel,
          user: payload.user,
          text,
        });
    });
    await recordSlackReply(runtime.db, job);
  };
  // The hint needs nobody's profile: it is worded from the mapping Zack keeps.
  if (!payload.text?.trim()) {
    const language = await languageOfSlackUser(runtime.db, payload.user);
    await reply(t(language, "serverSlack.commandHint"));
    return true;
  }
  const { actor } = await lookup(payload.user);
  // Only the person who typed the command sees the reply.
  const language = await slackLanguage(runtime.db, actor);
  if (!actor) {
    await recordSlackProblem(runtime.db, job, "unmapped_user");
    await reply(unmappedHint(language));
    return true;
  }
  const text = payload.text.replace(/\s+/gu, " ").trim();
  if (/^(?:hilfe|help)$/i.test(text)) {
    await reply(t(language, "serverSlack.help"));
    return true;
  }
  const digest = /^(?:übersicht|uebersicht|digest)\s+(an|aus|on|off)$/i.exec(
    text,
  );
  if (digest) {
    const on = /^(?:an|on)$/i.test(digest[1]);
    await runtime.db
      .update(schema.slackMember)
      .set({ digest: on, updatedAt: new Date().toISOString() })
      .where(eq(schema.slackMember.actorId, actor.id));
    await reply(
      t(language, on ? "serverSlack.digestOn" : "serverSlack.digestOff"),
    );
    return true;
  }
  // The server takes a person's task at any length: a long one keeps its
  // first words as the title and the whole text as the description.
  const chars = Array.from(text);
  const task = await slackTask(runtime, job, actor, {
    title: chars.slice(0, 120).join(""),
    body: chars.length > 120 ? text : undefined,
  });
  await reply(
    task
      ? t(language, "serverSlack.taskCreated", {
          task: mrkdwnTask(config, task),
        })
      : unmappedHint(language),
  );
  return true;
}

async function dispatch(runtime: Runtime, config: SlackConfig, job: Job) {
  const payload = job.payload as Record<string, unknown>;
  switch (payload.kind) {
    case "turn": {
      const turn = payload as TurnPayload;
      const card =
        turn.root !== turn.ts
          ? await notificationThread(runtime.db, turn.channel, turn.root)
          : undefined;
      const dependencies = slackDeps(config, runtime.db);
      if (card)
        return handleThreadReply(
          runtime,
          config,
          job,
          turn,
          card,
          dependencies.model,
        );
      return runTurn(runtime, config, dependencies, job, turn);
    }
    case "extracted":
      return runExtracted(runtime, config, payload as ExtractedPayload);
    case "command":
      return runCommand(
        runtime,
        config,
        job,
        payload as Record<string, string>,
      );
    case "action":
      return handleAction(runtime, config, job, payload);
    case "submit":
      return handleSubmit(runtime, config, job, payload);
    case "notify":
      return runNotify(runtime, config, job, payload);
    case "digest":
      return runDigest(runtime, config, job, payload);
    case "home":
      return publishHome(
        runtime,
        config,
        String(payload.team),
        String(payload.user),
      );
    case "unfurl":
      return runUnfurl(runtime, config, payload);
    case "huddle":
      await runHuddle(
        runtime,
        config,
        payload as HuddlePayload,
        slackDeps(config, runtime.db).extractor,
      );
      return true;
    case "huddle_share":
      await runHuddleShare(
        runtime,
        config,
        payload as HuddleSharePayload,
        slackDeps(config, runtime.db).extractor,
      );
      return true;
    default:
      return true;
  }
}

async function claim(db: Db) {
  const [job] = await db.transaction(async (tx) => {
    const [candidate] = await tx
      .select({ id: jobs.id })
      .from(jobs)
      .where(
        and(
          sql`${jobs.payload} is not null`,
          lte(jobs.availableAt, sql`now()`),
          sql`((${jobs.payload}->>'cardReply') is distinct from 'true' or not ${hasEarlierCardReply(jobs.payload)})`,
        ),
      )
      .orderBy(jobs.availableAt)
      .limit(1)
      .for("update", { skipLocked: true });
    return candidate
      ? tx
          .update(jobs)
          .set({
            availableAt: sql`now() + interval '2 minutes'`,
            attempts: sql`${jobs.attempts} + 1`,
          })
          .where(eq(jobs.id, candidate.id))
          .returning()
      : [];
  });
  return job?.payload ? job : undefined;
}

async function processJob(runtime: Runtime, config: SlackConfig, job: Job) {
  const { db } = runtime;
  const claimed = and(eq(jobs.id, job.id), eq(jobs.attempts, job.attempts));
  // Keep the lease while a long agent turn runs; a crash frees it in two minutes.
  const lease = setInterval(() => {
    void db
      .update(jobs)
      .set({ availableAt: sql`now() + interval '2 minutes'` })
      .where(claimed)
      .catch(() => undefined);
  }, 30_000);
  lease.unref?.();
  try {
    const finished = await dispatch(runtime, config, job);
    // A late-results job keeps its payload, so its retry button can requeue it.
    const keep =
      job.payload?.kind === "extracted"
        ? { state: { ...job.state, payload: job.payload } }
        : {};
    await db
      .update(jobs)
      .set(
        finished
          ? { payload: null, ...keep }
          : { availableAt: sql`now() + interval '3 seconds'`, attempts: 0 },
      )
      .where(claimed);
  } catch (error) {
    // Waiting (a lock, a transcription) or a 429 does not count as a failed attempt.
    const ratelimit =
      error instanceof SlackApiError && error.code === "ratelimited"
        ? Math.max(1, error.retryAfter)
        : undefined;
    if (error instanceof RetryLater || ratelimit) {
      await db
        .update(jobs)
        .set({
          availableAt: sql`now() + ${ratelimit ?? (error as RetryLater).seconds} * interval '1 second'`,
          attempts: sql`${jobs.attempts} - 1`,
        })
        .where(claimed);
      return;
    }
    const late = job.payload as ExtractedPayload | undefined;
    const notice = late?.kind === "extracted" && !!late.notice;
    const exhausted = job.attempts >= (notice ? noticeAttempts : maxAttempts);
    const delay = Math.min(
      3600,
      notice ? 10 * 2 ** job.attempts : 10 * job.attempts,
    );
    await recordSlackProblem(db, job, slackFailureReason(error));
    console.error("Zack konnte einen Slack-Auftrag nicht abschließen.");
    if (exhausted) {
      if (job.payload?.kind === "turn")
        await failTurn(runtime, config, job, job.payload as TurnPayload).catch(
          () => console.error("Zack konnte den Fehler nicht melden."),
        );
      // Late results never vanish silently: the job turns into a durable
      // notice with a retry button, posted with the same retries and 429 waits.
      if (late?.kind === "extracted" && !late.notice) {
        await db
          .update(jobs)
          .set({
            // Worded when it is posted, in the requester's language.
            payload: { ...late, notice: "undelivered" },
            attempts: 0,
            availableAt: sql`now()`,
          })
          .where(claimed);
        return;
      }
      await db
        .update(jobs)
        .set({
          payload: null,
          // Retain the original turn separately for the existing manual retry.
          state: sql`coalesce(${jobs.state}, '{}'::jsonb) || ${JSON.stringify(job.payload?.kind === "turn" || job.payload?.kind === "extracted" ? { payload: job.payload } : {})}::jsonb`,
        })
        .where(claimed);
    } else
      await db
        .update(jobs)
        .set({ availableAt: sql`now() + ${delay} * interval '1 second'` })
        .where(claimed);
  } finally {
    clearInterval(lease);
  }
}

const shared = globalThis as typeof globalThis & {
  zackSlackWorker?: { running: number; claiming: boolean };
};
shared.zackSlackWorker ??= { running: 0, claiming: false };
const worker = shared.zackSlackWorker;

export async function runSlackJobs(runtime: Runtime, config: SlackConfig) {
  if (!(await isAreaOn(runtime.db, "slack"))) return;
  if (worker.claiming) return;
  worker.claiming = true;
  const done: Promise<void>[] = [];
  try {
    while (worker.running < concurrency) {
      if (!(await isAreaOn(runtime.db, "slack"))) break;
      const job = await claim(runtime.db);
      if (!job) break;
      worker.running++;
      done.push(
        processJob(runtime, config, job).finally(() => {
          worker.running--;
        }),
      );
    }
  } finally {
    worker.claiming = false;
  }
  await Promise.all(done);
}

/** Runs due jobs until none are left (tests and the local replay). */
export async function drainSlackJobs(
  runtime: Runtime,
  config: SlackConfig,
  timeout = 30_000,
) {
  const deadline = Date.now() + timeout;
  for (;;) {
    await runSlackJobs(runtime, config);
    const due = await runtime.db
      .select({ id: jobs.id })
      .from(jobs)
      .where(
        and(
          sql`${jobs.payload} is not null`,
          lte(jobs.availableAt, sql`now()`),
        ),
      )
      .limit(1);
    if (!due.length && worker.running === 0 && !worker.claiming) return;
    if (Date.now() > deadline) throw new Error("Slack jobs did not drain.");
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

let lastScan = 0;
let lastDigest = 0;
let lastReceiptPrune = 0;
/** Periodic proactive work: inbox items to DMs, morning digests. */
export async function scanSlack(runtime: Runtime, config: SlackConfig) {
  const now = Date.now();
  if (now - lastReceiptPrune >= 60_000) {
    lastReceiptPrune = now;
    await pruneSlackReceipts(runtime.db);
  }
  if (!(await isAreaOn(runtime.db, "slack"))) return;
  if (now - lastScan >= 15_000) {
    lastScan = now;
    await scanNotifications(runtime);
  }
  if (now - lastDigest >= 60_000) {
    lastDigest = now;
    await scanDigests(runtime);
  }
  await runSlackJobs(runtime, config);
}
