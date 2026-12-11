import { t } from "@zack/i18n";
import { eq } from "drizzle-orm";
import {
  extractBatches,
  hasEvidence,
  normalizeEvidence,
} from "../ai/batches.ts";
import { handToAgent } from "../ai/handoff.ts";
import { createExtractor } from "../ai/index.ts";
import { AiUnavailable } from "../ai/run.ts";
import { createTranscriber } from "../ai/transcribe.ts";
import { type Db, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { Audit } from "../events.ts";
import { getFile } from "../files.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import { type VoiceFailure, voiceFailureText } from "../voice-failure.ts";
import type { OpContext } from "./define.ts";
import { checkText } from "./fields.ts";

type Source = typeof s.source.$inferSelect;
export const transcriberFor = (ctx: OpContext) =>
  ctx.transcriber === undefined
    ? createTranscriber(process.env)
    : ctx.transcriber;

export const transcriptionUnavailable = t(
  "de",
  "serverErrors.voiceUnavailable",
);

export async function processVoice(ctx: OpContext, source: Source) {
  async function save(
    patch: Partial<Source>,
    summary: string,
    generated?: { title: string; body: string | null },
    handoff?: string,
  ) {
    const afterCommit: ((db: Db) => Promise<void>)[] = [];
    const events = await writeTransaction(ctx.db, async (db) => {
      const [current] = await db
        .select()
        .from(s.source)
        .where(eq(s.source.id, source.id));
      if (
        current?.status !== "processing" ||
        current.meta?.processingAttempt !== source.meta?.processingAttempt
      )
        return null;
      const now = ctx.clock?.() ?? new Date();
      const audit = new Audit(db, {
        actorId: ctx.actor.id,
        via: ctx.via,
        op: "source.voice",
        at: now.toISOString(),
      });
      if (generated) {
        const [task] = await db
          .select()
          .from(s.task)
          .where(eq(s.task.sourceId, source.id));
        if (task && task.status !== "trash") {
          const title =
            current.meta?.generateTitle === true && task.title === current.title
              ? generated.title
              : undefined;
          const body =
            current.meta?.generateBody === true && task.body === null
              ? (generated.body ?? undefined)
              : undefined;
          if (title !== undefined || body !== undefined) {
            await audit.update("task", task, {
              title,
              body,
              updatedAt: now.toISOString(),
            });
            await audit.flush(
              t(
                await resolvedWorkspaceLanguage(db),
                "serverErrors.auditVoiceTaskCreated",
              ),
            );
          }
        }
      }
      if (handoff) {
        const [task] = await db
          .select({ num: s.task.num })
          .from(s.task)
          .where(eq(s.task.sourceId, source.id));
        await handToAgent(
          { ...ctx, db, now, audit, afterCommit },
          current,
          handoff,
          task,
        );
      }
      const meta = { ...current.meta, ...patch.meta };
      if (patch.status && patch.status !== "processing")
        delete meta.processingStartedAt;
      await audit.update("source", current, { ...patch, meta });
      await audit.flush(summary);
      return audit.events;
    });
    if (events) ctx.bus?.publish(events);
    for (const job of afterCommit)
      void job(ctx.db).catch(() =>
        console.error("Zack background job failed."),
      );
    return events !== null;
  }

  const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
  let { text } = source;
  if (!text) {
    const provider = transcriberFor(ctx);
    if (!provider) {
      await save(
        { status: "untranscribed", error: null },
        t(wsLanguage, "serverErrors.voiceUnavailable"),
      );
      return;
    }
    try {
      const file = await getFile(ctx, source.voiceFileId ?? "");
      text = (await provider.transcribe(file)).trim();
      if (!text) throw new Error("Empty transcript.");
    } catch {
      const reason = "transcription_failed";
      const message = voiceFailureText(reason, wsLanguage);
      await save(
        {
          status: "failed",
          error: message,
          meta: { voiceFailure: reason },
        },
        message,
      );
      return;
    }
    if (
      !(await save(
        { text },
        t(wsLanguage, "serverErrors.auditVoiceTranscribed"),
      ))
    )
      return;
  }

  if (
    source.meta?.generateTitle === false &&
    source.meta?.generateBody === false
  ) {
    await save(
      { status: "ready", error: null },
      t(wsLanguage, "serverErrors.auditVoiceProcessed"),
    );
    return;
  }

  let generated: { title: string; body: string | null };
  try {
    const result = await extractBatches(
      ctx.extractor ?? createExtractor(ctx.db),
      {
        source: { ...source, text },
        uploader: ctx.actor.handle,
        recipientLanguage: wsLanguage,
        projects: [],
        actors: [],
        openTasks: [],
        recentDoneTasks: [],
      },
    );
    const first = result.tasks[0];
    const body = first?.body ?? null;
    if (
      !first ||
      !hasEvidence(normalizeEvidence(text), first.evidence) ||
      (body &&
        (/[\r\n]/u.test(body) ||
          /^(?:[-*+•]|\d+[.)])\s/u.test(body) ||
          [
            ...new Intl.Segmenter("de", { granularity: "sentence" }).segment(
              body,
            ),
          ].length > 2))
    )
      throw new Error("Invalid task text.");
    checkText(ctx, "title", first.title, true);
    checkText(ctx, "body", body, true);
    generated = { title: first.title, body };
  } catch (error) {
    const reason: VoiceFailure =
      error instanceof AiUnavailable ? error.problem : "summary_failed";
    const message = voiceFailureText(reason, wsLanguage);
    await save(
      {
        status: "failed",
        error: message,
        meta: { voiceFailure: reason },
      },
      message,
      undefined,
      error instanceof AiUnavailable && error.persistent ? message : undefined,
    );
    return;
  }
  await save(
    { status: "ready", error: null },
    t(wsLanguage, "serverErrors.auditVoiceProcessed"),
    generated,
  );
}
