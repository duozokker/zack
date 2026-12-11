import { t } from "@zack/i18n";
import { and, eq, isNull } from "drizzle-orm";
import * as s from "../db/schema.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import type { RunContext } from "../ops/define.ts";
import { createTask } from "../ops/tasks.ts";
import { translateAiProblem } from "./problem.ts";

type Source = typeof s.source.$inferSelect;

/**
 * Without a model (no key, no credit, budget spent, no suitable model) a
 * source stays stored and one open, unassigned task asks a connected agent
 * to read it and do the work itself. One per source, ever (stored on the
 * source, so editing or finishing the task changes nothing); the title is
 * fixed so nothing a person wrote can make it invalid, and the task is not a
 * draft, so any agent can claim it. The body names the source and how to
 * fetch its text; for a voice note also the task it belongs to.
 */
export async function handToAgent(
  run: RunContext,
  source: Source,
  reason: string,
  task?: { num: number },
) {
  const voice = source.kind === "voice";
  const [claimed] = await run.db
    .update(s.source)
    .set({ handedOffAt: run.now.toISOString() })
    .where(and(eq(s.source.id, source.id), isNull(s.source.handedOffAt)))
    .returning({ id: s.source.id });
  if (!claimed) return;
  const language = await resolvedWorkspaceLanguage(run.db);
  const title = t(
    language,
    voice ? "sourceHandoff.voice" : "sourceHandoff.source",
  );
  const [project] = source.projectId
    ? await run.db
        .select({ slug: s.project.slug })
        .from(s.project)
        .where(eq(s.project.id, source.projectId))
    : [];
  // Agents' bodies allow two sentences: the cause and the instruction.
  const cause =
    (translateAiProblem(reason, language) ?? reason).split(
      /(?<=[.!?])\s+/u,
    )[0] ?? "";
  const fetch = `zack source get ${source.id} --text`;
  await createTask(
    run,
    {
      title,
      body: voice
        ? t(language, "sourceHandoff.voiceInstruction", {
            cause,
            fetch,
            task: String(task?.num ?? "?"),
          })
        : t(language, "sourceHandoff.sourceInstruction", { cause, fetch }),
      project: project?.slug,
      assignee: null,
      weight: "easy",
      confirmed: true,
    },
    voice ? undefined : { id: source.id, draft: false },
  );
  await run.audit.flush(t("de", "serverErrors.auditAiHandedOff"));
}
