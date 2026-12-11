import { type Translate, t, translator } from "@zack/i18n";
import {
  and,
  count,
  desc,
  eq,
  gte,
  inArray,
  isNotNull,
  isNull,
  lt,
  ne,
  notInArray,
  or,
  sql,
} from "drizzle-orm";
import { z } from "zod";
import { guardAgentPage } from "../agent-page.ts";
import {
  type FactSource,
  type MemoryJob,
  type MemoryJobInput,
  type MemoryJobOutput,
  type MemoryModel,
  memoryModelAvailable,
  runMemoryJob,
} from "../ai/memory.ts";
import { type Db, resultRows, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { Audit } from "../events.ts";
import {
  formatDigestLineData,
  formatDigestTitle,
  formatNoticeEntry,
} from "../inbox-copy.ts";
import { languageOfActor, resolvedWorkspaceLanguage } from "../language.ts";
import { docImportExample } from "../rules.ts";
import { differentLabels, trigramFloor, workThresholds } from "../similar.ts";
import { fieldLimits, textLimit } from "../text-limits.ts";
import { aiIdentity, ensureAiActor } from "./ai-actor.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import {
  date,
  datetime,
  daysAfter,
  getDoc,
  getProject,
  human,
  limit,
  owner,
  projectRef,
  recordId,
  slug,
  stamp,
  taskNumsIn,
  title,
  today,
} from "./fields.ts";
import {
  agentMayApply,
  checkAgentDailyLimit,
  checkDocPatch,
  createDocSuggestion,
  type DocPatch,
  docEffectiveOwnerId,
  docFreshnessAnchor,
  docReviewDays,
  findDuplicateDoc,
  freeDocSlug,
  getMemorySettings,
  guardMemoryText,
  type MemoryConfig,
  markDigestLineResolved,
  memoryWriteRoute,
  ownerAutonomy,
  personApproves,
  recordAppliedChange,
  requireCurrentPage,
  resolveDocBySlugOrAlias,
  resolveDocSuggestion,
  resolvePendingLinks,
  sharedWorkspaceLanguage,
  syncDocLinks,
  workspaceDay,
  workspaceDayStartUtc,
  workspaceHour,
} from "./memory-core.ts";
import { memoryVisibility } from "./memory-visibility.ts";
import {
  AlreadyThere,
  alreadyThereNote,
  createTask,
  DraftCeiling,
  notFiledNote,
} from "./tasks.ts";

export { docPlaybookSchema, docPlaybookStepSchema } from "./memory-core.ts";

type Doc = typeof s.doc.$inferSelect;

/** A closing note on a playbook task becomes a learning in the playbook's Verlauf. */
export async function recordPlaybookLearning(
  ctx: RunContext,
  task: typeof s.task.$inferSelect,
  note: string,
) {
  if (!task.playbookDocId || !note.trim()) return;
  const [doc] = await ctx.db
    .select()
    .from(s.doc)
    .where(eq(s.doc.id, task.playbookDocId));
  if (!doc || doc.archivedAt) return;
  guardMemoryText(ctx, { note });
  const [project] = task.projectId
    ? await ctx.db
        .select({ slug: s.project.slug })
        .from(s.project)
        .where(eq(s.project.id, task.projectId))
    : [];
  const text = `${project ? `[${project.slug}] ` : ""}${task.title}: ${note.trim()}`;
  await ctx.audit.insert("doc_entry", {
    docId: doc.id,
    at: stamp(ctx),
    kind: "learning",
    text,
    source: `Z-${task.num}`,
    sourceRef: project ? `project:${project.slug}` : null,
    actorId: ctx.actor.id,
  });
  await syncDocLinks(ctx, doc.id);
}

async function versionDoc(ctx: RunContext, doc: Doc) {
  await ctx.audit.insert("doc_version", {
    docId: doc.id,
    title: doc.title,
    standMd: doc.standMd,
    agentNotes: doc.agentNotes,
    bodyMd: doc.bodyMd,
    actorId: ctx.actor.id,
    at: stamp(ctx),
  });
}

/** Creates a page; an agent's page is always a draft for its human. */
export async function insertMemoryDoc(
  ctx: RunContext,
  values: Omit<
    typeof s.doc.$inferInsert,
    "createdBy" | "updatedBy" | "updatedAt" | "ownerId" | "draft"
  >,
  settings: MemoryConfig,
  options: { draft?: boolean } = {},
) {
  const route = memoryWriteRoute(ctx, null);
  guardAgentPage(ctx.actor, values, "create");
  if (route === "draft") await checkAgentDailyLimit(ctx, "page", settings);
  const draft = route === "draft" || !!options.draft;
  const now = stamp(ctx);
  const created = await ctx.audit.insert("doc", {
    ...values,
    ownerId:
      ctx.actor.kind === "agent" ? (ctx.actor.ownerId ?? null) : ctx.actor.id,
    draft,
    standUpdatedAt: values.standMd ? now : null,
    standUpdatedBy: values.standMd ? ctx.actor.id : null,
    agentNotesUpdatedAt: values.agentNotes ? now : null,
    agentNotesUpdatedBy: values.agentNotes ? ctx.actor.id : null,
    verifiedAt: draft ? null : now,
    verifiedBy: draft ? null : ctx.actor.id,
    createdBy: ctx.actor.id,
    updatedBy: ctx.actor.id,
    updatedAt: now,
  });
  await versionDoc(ctx, created);
  await syncDocLinks(ctx, created.id);
  await resolvePendingLinks(ctx, "doc", created.id, [
    created.slug,
    ...created.aliases,
  ]);
  return created;
}

const verlaufFields = {
  text: z.string().trim().min(1).describe("One fact."),
  source: z
    .string()
    .trim()
    .min(1)
    .max(fieldLimits.factSource)
    .describe("notes.md, meeting:2026-12-08, URL."),
  sourceRef: z.string().trim().max(300).optional(),
  quote: z.string().trim().max(500).optional(),
  saidBy: z.string().trim().max(120).optional(),
};

const docRemember = defineOp({
  name: "doc.remember",
  summary:
    "Add a fact (Verlauf); a Stand applies on your person's page, else waits as a suggestion.",
  kind: "write",
  positional: ["text"],
  input: z.strictObject({
    doc: slug.optional(),
    project: projectRef.optional(),
    title: title.max(140).optional(),
    ...verlaufFields,
    kind: z.enum(["note", "decision", "learning", "correction"]).optional(),
    at: datetime.optional(),
    standMd: z.string().optional(),
    agentNotes: z.string().optional(),
    expectedUpdatedAt: z
      .string()
      .min(1)
      .max(64)
      .optional()
      .describe("Current updatedAt from doc.get."),
    entityType: z.string().trim().max(40).optional(),
  }),
  async handler(ctx, input) {
    const settings = await getMemorySettings(ctx);
    const vis = memoryVisibility(ctx.actor);
    // A person's fact is never refused for its length; an agent's is one fact.
    const max = textLimit("fact", ctx.actor.kind);
    if (Array.from(input.text).length > max)
      validation(
        `text too long: ${Array.from(input.text).length}/${max} characters.`,
        "Write one fact per entry.",
      );
    guardMemoryText(ctx, {
      text: input.text,
      source: input.source,
      sourceRef: input.sourceRef,
      quote: input.quote,
      saidBy: input.saidBy,
    });
    const patch: DocPatch = {};
    if (input.standMd !== undefined) patch.standMd = input.standMd;
    if (input.agentNotes !== undefined) patch.agentNotes = input.agentNotes;
    checkDocPatch(ctx, patch, settings);

    const project = input.project ? await getProject(ctx, input.project) : null;
    let target: Doc | null = null;
    if (input.doc) {
      target = found(await resolveDocBySlugOrAlias(ctx, input.doc), "Document");
    } else if (input.title) {
      const dup = await findDuplicateDoc(ctx, {
        title: input.title,
        standMd: input.standMd,
      });
      if (dup)
        [target] = await ctx.db
          .select()
          .from(s.doc)
          .where(eq(s.doc.id, dup.id));
    } else if (project) {
      [target] = await ctx.db
        .select()
        .from(s.doc)
        .where(
          and(
            vis.canSeeDoc(),
            eq(s.doc.projectId, project.id),
            isNull(s.doc.archivedAt),
            eq(s.doc.draft, false),
          ),
        )
        .orderBy(
          sql`case when ${s.doc.kind} = 'entity' then 0 else 1 end`,
          desc(s.doc.updatedAt),
        )
        .limit(1);
    }
    if (!target && !input.title)
      validation(
        "Pass doc, a project that has a page, or title for a new page.",
      );
    if (target?.archivedAt)
      conflict(
        "This page is archived. Ask a human to restore it, or remember into another page.",
      );

    if (!target) {
      target = await insertMemoryDoc(
        ctx,
        {
          slug: await freeDocSlug(ctx, input.title ?? "seite"),
          title: input.title ?? "Seite",
          kind: "entity",
          entityType: input.entityType ?? null,
          projectId: project?.id ?? null,
          standMd: input.standMd ?? null,
          agentNotes: input.agentNotes ?? null,
          bodyMd: "",
        },
        settings,
      );
    }
    const [existing] = await ctx.db
      .select()
      .from(s.docEntry)
      .where(
        and(
          eq(s.docEntry.docId, target.id),
          inArray(s.docEntry.reviewState, ["accepted", "pending"]),
          sql`lower(trim(${s.docEntry.text})) = lower(trim(${input.text}))`,
          sql`lower(trim(${s.docEntry.source})) = lower(trim(${input.source}))`,
        ),
      )
      .limit(1);
    const entry =
      existing ??
      (await ctx.audit.insert("doc_entry", {
        docId: target.id,
        at: input.at ?? stamp(ctx),
        kind: input.kind ?? "note",
        text: input.text,
        source: input.source,
        sourceRef: input.sourceRef ?? null,
        quote: input.quote ?? null,
        saidBy: input.saidBy ?? null,
        actorId: ctx.actor.id,
      }));

    let outcome: "verlauf" | "verlauf+stand" | "verlauf+suggestion" | "draft" =
      target.draft && target.createdBy === ctx.actor.id && !existing
        ? "draft"
        : "verlauf";
    let suggestionId: string | undefined;
    const changed: DocPatch = {};
    if (patch.standMd !== undefined && patch.standMd !== target.standMd) {
      changed.standMd = patch.standMd;
      changed.standSources = [...new Set([...target.standSources, entry.id])];
    }
    if (
      patch.agentNotes !== undefined &&
      patch.agentNotes !== target.agentNotes
    )
      changed.agentNotes = patch.agentNotes;
    if (Object.keys(changed).length && outcome !== "draft") {
      // An agent's Stand applies on its own person's page; a fact still
      // waiting in an import never does.
      const backed =
        entry.reviewState === "accepted" && (await agentMayApply(ctx, target));
      const route = memoryWriteRoute(ctx, target, changed, backed);
      if (route === "applied") {
        await checkAgentDailyLimit(ctx, "suggestion", settings);
        requireCurrentPage(target, changed, input.expectedUpdatedAt);
      }
      if (route === "suggestion") {
        const suggestion = await createDocSuggestion(
          ctx,
          target,
          changed,
          `${input.source}: ${input.text.slice(0, 120)}`,
        );
        suggestionId = suggestion.suggestionId;
        outcome = "verlauf+suggestion";
      } else {
        const now = new Date(
          Math.max(ctx.now.getTime(), Date.parse(target.updatedAt) + 1),
        ).toISOString();
        const updated = await ctx.audit.update("doc", target, {
          ...changed,
          ...(changed.standMd !== undefined
            ? { standUpdatedAt: now, standUpdatedBy: ctx.actor.id }
            : {}),
          ...(changed.agentNotes !== undefined
            ? { agentNotesUpdatedAt: now, agentNotesUpdatedBy: ctx.actor.id }
            : {}),
          ...(ctx.actor.kind === "human"
            ? { staleFlaggedAt: null, fadedAt: null }
            : {}),
          updatedBy: ctx.actor.id,
          updatedAt: now,
        });
        await versionDoc(ctx, updated);
        if (route === "applied") {
          // The links belong to the change that taking it back reverts.
          await syncDocLinks(ctx, target.id);
          await recordAppliedChange(ctx, target, updated, input.source, {
            quote: input.quote,
          });
        }
        outcome = "verlauf+stand";
      }
    }
    await syncDocLinks(ctx, target.id);
    return {
      outcome,
      doc: target.slug,
      entryId: entry.id,
      deduplicated: Boolean(existing),
      draft: target.draft,
      ...(suggestionId ? { suggestionId } : {}),
    };
  },
});

const docVerify = defineOp({
  name: "doc.verify",
  summary: "Confirm a page is current; this publishes an agent's draft.",
  kind: "write",
  mcp: "code-only",
  positional: ["slug"],
  input: z.strictObject({
    slug,
    verifyEveryDays: z
      .number()
      .int()
      .min(7)
      .max(730)
      .nullable()
      .optional()
      .describe("Review interval in days; null for the default."),
  }),
  async handler(ctx, { slug, verifyEveryDays }) {
    human(ctx);
    const doc = await getDoc(ctx, slug);
    if (doc.draft && doc.archivedAt)
      conflict("Restore the page before publishing it.");
    // Confirming an agent's draft is what publishes it.
    const updated = await ctx.audit.update("doc", doc, {
      ...(doc.draft
        ? { draft: false, ownerId: doc.ownerId ?? ctx.actor.id }
        : {}),
      verifiedAt: stamp(ctx),
      verifiedBy: ctx.actor.id,
      staleFlaggedAt: null,
      fadedAt: null,
      ...(verifyEveryDays !== undefined ? { verifyEveryDays } : {}),
    });
    if (doc.draft)
      await markDigestLineResolved(ctx, "doc_draft", doc.slug, "approved");
    await markDigestLineResolved(ctx, "stale_doc", doc.slug, "verified");
    return updated;
  },
});

/** Runs a playbook page for a project: one task per step. */
export async function runPlaybook(
  ctx: RunContext,
  slug: string,
  projectSlug: string,
) {
  const doc = await getDoc(ctx, slug);
  if (doc.kind !== "playbook" || !doc.playbook?.steps.length)
    validation(
      "This page is not a playbook with steps.",
      "Set its steps with doc.playbook first.",
    );
  if (doc.archivedAt || doc.draft)
    conflict("Approve or restore the playbook before running it.");
  const project = await getProject(ctx, projectSlug);
  if (project.archivedAt) conflict("Choose an active project.");
  const ownerId = await docEffectiveOwnerId(ctx, doc);
  const [ownerActor] = await ctx.db
    .select()
    .from(s.actor)
    .where(eq(s.actor.id, ownerId));
  const [ownerAgent] = await ctx.db
    .select()
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "agent"),
        eq(s.actor.ownerId, ownerId),
        isNull(s.actor.disabledAt),
      ),
    )
    .limit(1);
  const tasks = [];
  for (const step of doc.playbook.steps) {
    const requiresApproval = Boolean(step.requiresApproval);
    // A step that needs approval is big work: finishing it sends it to the
    // owner's review instead of closing it.
    const weight = requiresApproval ? "big" : (step.weight ?? "easy");
    const assignee =
      step.defaultAssignee === "owner"
        ? (ownerActor?.handle ?? null)
        : step.defaultAssignee === "agent" && weight !== "hard"
          ? ctx.actor.kind === "agent"
            ? ctx.actor.handle
            : (ownerAgent?.handle ?? null)
          : null;
    const task = await createTask(ctx, {
      title: step.title,
      body: step.body ?? `Playbook: [[${doc.slug}]]`,
      fromPlaybook: true,
      project: project.slug,
      weight,
      assignee,
      dueOn: step.dayOffset
        ? daysAfter(new Date(today(ctx)), step.dayOffset)
            .toISOString()
            .slice(0, 10)
        : undefined,
      tags: [
        `playbook:${doc.slug}`,
        ...(requiresApproval ? ["braucht-freigabe"] : []),
      ],
      playbookDocId: doc.id,
    });
    tasks.push({
      num: task.num,
      title: task.title,
      status: task.status,
      weight: task.weight,
      assignee,
      requiresApproval,
    });
  }
  await ctx.audit.insert("doc_entry", {
    docId: doc.id,
    at: stamp(ctx),
    kind: "note",
    text: t(
      await resolvedWorkspaceLanguage(ctx.db),
      "memoryUpkeep.playbookStarted",
      {
        project: project.slug,
        tasks: tasks.map((task) => `[[Z-${task.num}]]`).join(", "),
      },
    ),
    source: `project:${project.slug}`,
    actorId: ctx.actor.id,
  });
  await syncDocLinks(ctx, doc.id);
  return { playbook: doc.slug, project: project.slug, tasks };
}

const settingFields = {
  projectDormantDays: z.number().int().min(1).max(365),
  pageVerifyDays: z.number().int().min(7).max(730),
  playbookVerifyDays: z.number().int().min(7).max(365),
  staleFadeGraceDays: z.number().int().min(1).max(180),
  draftExpireDays: z.number().int().min(1).max(180),
  agentMaxPagesPerDay: z.number().int().min(1).max(100),
  agentMaxSuggestionsPerDay: z.number().int().min(1).max(200),
  standMaxChars: z.number().int().min(300).max(4000),
  agentNotesMaxChars: z.number().int().min(500).max(12000),
  oversizedDocChars: z.number().int().min(2000).max(100000),
  standDriftEntries: z.number().int().min(1).max(50),
  upkeepHourBerlin: z.number().int().min(0).max(23),
  digestHourBerlin: z.number().int().min(0).max(23),
};

const docSettings = defineOp({
  name: "doc.settings",
  mcp: "code-only",
  summary:
    "Owner only. Show the memory settings (fade and sleep periods, agent limits, upkeep hours); pass fields to change them.",
  kind: "write",
  input: z.strictObject(settingFields).partial(),
  async handler(ctx, input) {
    owner(ctx);
    const [existing] = await ctx.db
      .select()
      .from(s.memorySettings)
      .where(eq(s.memorySettings.id, s.memorySettingsId));
    if (!existing)
      await ctx.audit.insert("memory_settings", {
        id: s.memorySettingsId,
        ...input,
      });
    else if (Object.keys(input).length)
      await ctx.audit.update("memory_settings", existing, input);
    return getMemorySettings(ctx);
  },
});

// ---- Nightly upkeep ----

/** What one pass may change, so a backlog spreads over nights instead of landing at once. */
export const upkeepCaps = {
  dormant: 5,
  stale: 10,
  faded: 10,
  modelJobs: 3,
  factChecks: 5,
};
const digestMaxLines = 15;

function memoryModel(ctx: OpContext): MemoryModel | null | undefined {
  return ctx.memoryModel;
}

/** One small unassigned task an agent can claim; never twice for one issue. */
async function upkeepTask(
  ctx: RunContext,
  doc: Pick<
    Doc,
    "id" | "slug" | "title" | "projectId" | "ownerId" | "createdBy"
  >,
  tag: string,
  wording: UpkeepWording,
) {
  const [open] = await ctx.db
    .select({ id: s.task.id })
    .from(s.task)
    .where(
      and(
        notInArray(s.task.status, ["done", "trash"]),
        sql`${s.task.tags} @> array[${tag}]::text[]`,
      ),
    )
    .limit(1);
  if (open) return false;
  const [taskTitle, body] = wording(
    translator(await resolvedWorkspaceLanguage(ctx.db)),
  );
  const [creator] = await ctx.db
    .select()
    .from(s.actor)
    .where(eq(s.actor.id, await docEffectiveOwnerId(ctx, doc)));
  const [project] = doc.projectId
    ? await ctx.db
        .select({ slug: s.project.slug })
        .from(s.project)
        .where(eq(s.project.id, doc.projectId))
    : [];
  await createTask(
    { ...ctx, actor: creator ?? ctx.actor },
    {
      title: taskTitle.slice(0, 100),
      body,
      project: project?.slug,
      assignee: null,
      weight: "easy",
      priority: "low",
      tags: ["upkeep", tag],
      confirmed: true,
    },
  );
  await ctx.audit.flush(`Created upkeep task for ${doc.slug}.`);
  return true;
}

async function hasOpenSuggestion(ctx: OpContext, docId: string) {
  const [open] = await ctx.db
    .select({ id: s.docSuggestion.id })
    .from(s.docSuggestion)
    .where(
      and(
        isNull(s.docSuggestion.resolvedAt),
        or(
          eq(s.docSuggestion.docId, docId),
          eq(s.docSuggestion.mergeDocId, docId),
        ),
      ),
    )
    .limit(1);
  return Boolean(open);
}

type UpkeepWording = (translate: Translate) => [title: string, body: string];

type ModelWork = {
  job: MemoryJob;
  doc: Doc;
  duplicate?: Doc;
  input: MemoryJobInput[MemoryJob];
  fallback: [tag: string, wording: UpkeepWording];
};

/**
 * Runs a model job after the pass has committed, outside the write lock, then
 * writes its result in a short transaction as "Zack KI": a suggestion or a
 * digest line, never a change to a published page. Whatever it writes is
 * rolled back together on failure, before the agent task takes over. Every
 * queued source check ends in exactly one counted outcome.
 */
function queueModelWork(ctx: RunContext, work: ModelWork) {
  const day = workspaceDay(ctx);
  ctx.afterCommit.push(async (db: Db) => {
    // A provider or schema failure is a result too: "failed".
    const result = await runMemoryJob(
      db,
      work.job,
      work.input,
      memoryModel(ctx),
    ).catch(() => null);
    await writeTransaction(db, async (tx) => {
      const at = (ctx.clock?.() ?? ctx.now).toISOString();
      const audit = new Audit(tx, {
        actorId: null,
        via: "system",
        op: "doc.upkeep",
        at,
      });
      const base = {
        ...ctx,
        db: tx,
        audit,
        now: new Date(at),
        afterCommit: [],
      };
      const outcome = await (async (): Promise<FactOutcome> => {
        const [doc] = await tx
          .select()
          .from(s.doc)
          .where(eq(s.doc.id, work.doc.id));
        // The page moved on: it stays due and is checked again.
        if (!doc || doc.updatedAt !== work.doc.updatedAt || doc.archivedAt)
          return "discarded";
        if (await hasOpenSuggestion(base, doc.id)) return "discarded";
        if (!result) {
          await upkeepTask(base, doc, ...work.fallback);
          return "failed";
        }
        const ai = await ensureAiActor(tx, audit);
        try {
          return await tx.transaction(async (inner) => {
            const run = {
              ...base,
              db: inner,
              actor: ai,
              audit: new Audit(inner, {
                actorId: ai.id,
                via: "system",
                op: "doc.upkeep",
                at,
              }),
            };
            if (work.job === "fact_check")
              return writeFactCheck(
                run,
                doc,
                result as MemoryJobOutput["fact_check"],
                work.input as MemoryJobInput["fact_check"],
              );
            if (work.job === "merge_proposal" && work.duplicate)
              return writeMergeProposal(
                run,
                doc,
                work.duplicate,
                result as MemoryJobOutput["merge_proposal"],
              );
            const proposal = result as MemoryJobOutput["stand_refresh"];
            await createDocSuggestion(
              run,
              doc,
              {
                standMd: proposal.standMd,
                standSources: proposal.standSources,
              },
              proposal.reason,
            );
            await run.audit.flush(`Proposed a Stand for ${doc.slug}.`);
            return "proposed";
          });
        } catch {
          // A refused or over-limit proposal falls back to the agent task.
          await upkeepTask(base, doc, ...work.fallback);
          return "failed";
        }
      })();
      if (work.job === "fact_check") await countFactCheck(tx, day, outcome);
    });
  });
}

type FactOutcome =
  | "supported"
  | "proposed"
  | "flagged"
  | "discarded"
  | "failed";

/** Adds one finished check to the night's summary (memory_upkeep_run). */
async function countFactCheck(db: Db, day: string, outcome: FactOutcome) {
  const path = `{factCheck,results,${outcome}}`;
  await db
    .update(s.memoryUpkeepRun)
    .set({
      summary: sql`case when ${s.memoryUpkeepRun.summary} #> '{factCheck,results}' is null then ${s.memoryUpkeepRun.summary} else jsonb_set(${s.memoryUpkeepRun.summary}, ${path}::text[], to_jsonb(coalesce((${s.memoryUpkeepRun.summary} #>> ${path}::text[])::int, 0) + 1)) end`,
    })
    .where(eq(s.memoryUpkeepRun.dayBerlin, day));
}

const clipLine = (text: string, max: number) =>
  text.length > max ? `${text.slice(0, max - 1)}…` : text;

const autoMergeDailyCap = 3;

// Only line endings differ between two copies of the same text: spaces,
// tabs and blank lines can be code or indentation, so they must match.
const normalizeMd = (text: string | null | undefined) =>
  (text ?? "").replace(/\r\n?/g, "\n");

async function autoMergesToday(ctx: OpContext) {
  const since = workspaceDayStartUtc(ctx);
  const [{ total }] = await ctx.db
    .select({ total: count() })
    .from(s.event)
    .where(
      and(
        eq(s.event.op, "doc.upkeep"),
        gte(s.event.at, since),
        // A merge leaves its decision entry, sourced upkeep:merge:<slug>.
        sql`exists (
          select 1 from jsonb_array_elements(${s.event.changes}) as change
          where change->>'entity' = 'doc_entry'
            and change->'after'->>'source' like 'upkeep:merge:%'
        )`,
      ),
    );
  return total;
}

/**
 * Deterministic automatic merge without a model call. Only merges a pair in
 * the same project with the same owner (not under "approval" autonomy, neither
 * fixed/playbook/agent-manual, neither on either side of an open suggestion)
 * where identity is proven in code: normalized Markdown content is identical
 * (with no unique secondary entries), or one page has no content and no
 * sources/entries of its own. Preserves source references, adds the duplicate
 * slug/aliases to the primary page, repoints incoming doc links, archives the
 * duplicate, and records a single revertable Notiert `doc_change`.
 */
async function tryDeterministicMerge(
  ctx: RunContext,
  firstId: string,
  secondId: string,
): Promise<boolean> {
  const [first, second] = await Promise.all([
    ctx.db
      .select()
      .from(s.doc)
      .where(eq(s.doc.id, firstId))
      .then((rows) => rows[0]),
    ctx.db
      .select()
      .from(s.doc)
      .where(eq(s.doc.id, secondId))
      .then((rows) => rows[0]),
  ]);
  if (
    !first ||
    !second ||
    first.archivedAt ||
    second.archivedAt ||
    first.draft ||
    second.draft ||
    first.fadedAt ||
    second.fadedAt
  )
    return false;
  if (
    (await hasOpenSuggestion(ctx, first.id)) ||
    (await hasOpenSuggestion(ctx, second.id))
  )
    return false;
  // Same project and same effective owner only.
  if (first.projectId !== second.projectId) return false;
  const ownerA = await docEffectiveOwnerId(ctx, first);
  const ownerB = await docEffectiveOwnerId(ctx, second);
  if (ownerA !== ownerB) return false;
  if ((await ownerAutonomy(ctx, ownerA)) === "approval") return false;
  if (
    personApproves(first) ||
    personApproves(second) ||
    first.kind === "playbook" ||
    second.kind === "playbook"
  )
    return false;

  const [entriesA, entriesB] = await Promise.all([
    ctx.db
      .select({ text: s.docEntry.text, source: s.docEntry.source })
      .from(s.docEntry)
      .where(
        and(
          eq(s.docEntry.docId, first.id),
          inArray(s.docEntry.reviewState, ["accepted", "pending"]),
        ),
      ),
    ctx.db
      .select({ text: s.docEntry.text, source: s.docEntry.source })
      .from(s.docEntry)
      .where(
        and(
          eq(s.docEntry.docId, second.id),
          inArray(s.docEntry.reviewState, ["accepted", "pending"]),
        ),
      ),
  ]);
  const isEmpty = (d: Doc, entries: { text: string; source: string }[]) =>
    !d.bodyMd?.trim() &&
    !d.standMd?.trim() &&
    !d.agentNotes?.trim() &&
    d.standSources.length === 0 &&
    entries.length === 0;
  const entryKey = (e: { text: string; source: string }) =>
    `${e.text.trim().toLowerCase()}\0${e.source.trim().toLowerCase()}`;
  const hasAllEntries = (
    primaryEntries: { text: string; source: string }[],
    secondaryEntries: { text: string; source: string }[],
  ) => {
    if (!secondaryEntries.length) return true;
    const set = new Set(primaryEntries.map(entryKey));
    return secondaryEntries.every((entry) => set.has(entryKey(entry)));
  };

  let primary: Doc;
  let duplicate: Doc;
  const emptyA = isEmpty(first, entriesA);
  const emptyB = isEmpty(second, entriesB);
  if (emptyB && !emptyA) {
    primary = first;
    duplicate = second;
  } else if (emptyA && !emptyB) {
    primary = second;
    duplicate = first;
  } else {
    const olderFirst = first.createdAt <= second.createdAt;
    primary = olderFirst ? first : second;
    duplicate = olderFirst ? second : first;
    const pEntries = olderFirst ? entriesA : entriesB;
    const dEntries = olderFirst ? entriesB : entriesA;
    const sameContent =
      normalizeMd(primary.bodyMd) === normalizeMd(duplicate.bodyMd) &&
      normalizeMd(primary.standMd) === normalizeMd(duplicate.standMd) &&
      normalizeMd(primary.agentNotes) === normalizeMd(duplicate.agentNotes) &&
      hasAllEntries(pEntries, dEntries);
    if (!sameContent) return false;
  }

  const ai = await ensureAiActor(ctx.db, ctx.audit);
  const lang = await sharedWorkspaceLanguage(ctx.db);
  const now = new Date(
    Math.max(
      ctx.now.getTime(),
      Date.parse(primary.updatedAt) + 1,
      Date.parse(duplicate.updatedAt) + 1,
    ),
  ).toISOString();
  const mergedSources = [
    ...new Set([...primary.standSources, ...duplicate.standSources]),
  ];
  const mergedAliases = [
    ...new Set(
      [...primary.aliases, duplicate.slug, ...duplicate.aliases].filter(
        (alias) => alias !== primary.slug,
      ),
    ),
  ];
  const run: RunContext = {
    ...ctx,
    actor: ai,
    audit: new Audit(ctx.db, {
      actorId: ai.id,
      via: "system",
      op: "doc.upkeep",
      at: now,
    }),
  };
  const updated = await run.audit.update("doc", primary, {
    standSources: mergedSources,
    aliases: mergedAliases,
    updatedBy: ai.id,
    updatedAt: now,
  });
  await run.audit.update("doc", duplicate, {
    archivedAt: now,
    updatedBy: ai.id,
    updatedAt: now,
  });
  // Repoint incoming links from the archived duplicate to the live primary.
  await run.db
    .update(s.docLink)
    .set({ targetDocId: primary.id })
    .where(eq(s.docLink.targetDocId, duplicate.id));
  await run.audit.insert("doc_entry", {
    docId: primary.id,
    at: now,
    kind: "decision",
    text: t(lang, "memoryUpkeep.mergeDecision", { slug: duplicate.slug }),
    source: `upkeep:merge:${duplicate.slug}`,
    actorId: ai.id,
  });
  await syncDocLinks(run, primary.id);
  await recordAppliedChange(
    run,
    primary,
    updated,
    t(lang, "memoryUpkeep.mergeSource", { title: duplicate.title }),
    {
      summary: t(lang, "memoryUpkeep.mergeSummary", {
        slug: duplicate.slug,
        primary: primary.slug,
      }),
    },
  );
  await run.audit.flush(
    `Recorded Notiert note for merge of ${duplicate.slug} into ${primary.slug}.`,
  );
  return true;
}

/**
 * Records a model-proposed merge as a suggestion for a person. Model output
 * never auto-merges or archives a page; a human decides in the daily digest.
 */
async function writeMergeProposal(
  run: RunContext,
  doc: Doc,
  expectedDuplicate: Doc,
  proposal: MemoryJobOutput["merge_proposal"],
): Promise<FactOutcome> {
  const [duplicate] = await run.db
    .select()
    .from(s.doc)
    .where(eq(s.doc.id, expectedDuplicate.id));
  if (
    !duplicate ||
    duplicate.updatedAt !== expectedDuplicate.updatedAt ||
    duplicate.archivedAt ||
    duplicate.draft ||
    duplicate.fadedAt ||
    (await hasOpenSuggestion(run, doc.id)) ||
    (await hasOpenSuggestion(run, duplicate.id))
  )
    return "discarded";
  await createDocSuggestion(
    run,
    doc,
    { standMd: proposal.standMd },
    proposal.reason,
    { mergeDocId: duplicate.id },
  );
  await run.audit.flush(
    `Proposed a merge of ${duplicate.slug} into ${doc.slug}.`,
  );
  return "proposed";
}

/**
 * Writes what the source check found. The server's model never changes a
 * published Stand. A statement a source contradicts becomes a suggestion for
 * the page's person (the exact passage, its replacement, the source and a
 * literal quote from that source's own content); accepting it is the normal
 * suggestion path. Anything the server cannot check (a passage not in the
 * Stand once, a quote that is blank or not literally in the source, text the
 * guard refuses) and a statement no source supports are kept on the page as
 * "Nicht belegt" until it changes. Both reach the person through the next
 * digest (deliverDigests). Sources that changed while the model read them
 * drop the result; the page stays due.
 */
async function writeFactCheck(
  run: RunContext,
  doc: Doc,
  result: MemoryJobOutput["fact_check"],
  input: MemoryJobInput["fact_check"],
): Promise<FactOutcome> {
  if (
    JSON.stringify(await factSources(run, doc)) !==
    JSON.stringify(input.sources)
  )
    return "discarded";
  const checked = (factFlag: string | null = null) =>
    run.db
      .update(s.doc)
      .set({ factCheckedAt: run.now.toISOString(), factFlag })
      .where(eq(s.doc.id, doc.id));
  const guarded = (fields: Record<string, string | null>) => {
    try {
      guardMemoryText(run, fields);
      return true;
    } catch {
      return false;
    }
  };
  // A further statement no source supports stays on the page as
  // "Nicht belegt", next to a proposed correction.
  const alsoUnsupported =
    result.unsupported && guarded({ unsupported: result.unsupported })
      ? clipLine(result.unsupported, 300)
      : null;
  if (result.verdict === "supported" && !alsoUnsupported) {
    await checked();
    return "supported";
  }
  const wsLanguage = await resolvedWorkspaceLanguage(run.db);
  const reason = guarded({ reason: result.reason, passage: result.passage })
    ? result.reason
    : t(wsLanguage, "serverInbox.factFlagUnverified");
  const flag = async (why = reason) => {
    await checked(clipLine(why, 300));
    await run.audit.flush(`Flagged an unchecked fact on ${doc.slug}.`);
    return "flagged" as const;
  };
  if (result.verdict === "unsupported") return flag();
  if (result.verdict === "supported") return flag(alsoUnsupported ?? reason);

  const source = input.sources.find((item) => item.ref === result.ref);
  const stand = doc.standMd ?? "";
  const passage = result.passage ?? "";
  const quote = result.quote?.trim() ?? "";
  const at = passage.trim() ? stand.indexOf(passage) : -1;
  if (
    !source ||
    !/[\p{L}\p{N}]/u.test(quote) ||
    !source.content.includes(quote) ||
    at < 0 ||
    stand.indexOf(passage, at + 1) >= 0 ||
    result.replacement === null ||
    !guarded({
      replacement: result.replacement,
      quote,
      reason: result.reason,
      ref: result.ref,
    })
  )
    return flag(t(wsLanguage, "serverInbox.factFlagUnquoted"));
  const standMd =
    stand.slice(0, at) + result.replacement + stand.slice(at + passage.length);
  await createDocSuggestion(
    run,
    doc,
    { standMd },
    clipLine(`Laut ${source.label}: „${quote}“`, 300),
    {
      correction: {
        passage,
        replacement: result.replacement,
        ref: source.ref,
        label: source.label,
        quote,
        reason: result.reason,
      },
    },
  );
  await run.audit.flush(`Proposed a correction for ${doc.slug}.`);
  await checked(alsoUnsupported);
  return "proposed";
}

const refPattern =
  /\b(source|meeting|comment|entry):([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\b/gi;
const bareId =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * What a page's Stand is checked against: its newest Verlauf entries and the
 * record each of them or the Stand cites, in every form doc.remember takes
 * (`Z-12`, `source:<id>`, `meeting:<id>`, `comment:<id>`, `entry:<id>`, and a
 * bare id for older imports), with that record's own text. Only what the
 * page's person may read.
 */
async function factSources(ctx: RunContext, doc: Doc): Promise<FactSource[]> {
  const entries = await ctx.db
    .select()
    .from(s.docEntry)
    .where(
      and(
        eq(s.docEntry.docId, doc.id),
        eq(s.docEntry.reviewState, "accepted"),
        // The check's own corrections are no source for the next check.
        sql`not exists (select 1 from ${s.actor} where ${s.actor.id} = ${s.docEntry.actorId} and ${aiIdentity})`,
      ),
    )
    .orderBy(desc(s.docEntry.at), desc(s.docEntry.id))
    .limit(12);
  const nums = new Set<number>();
  const cited = {
    source: new Set<string>(),
    comment: new Set<string>(),
    entry: new Set<string>(),
  };
  const ownIds = new Set(entries.map((e) => e.id));
  for (const text of [
    doc.standMd ?? "",
    ...entries.map((e) => `${e.source} ${e.sourceRef ?? ""}`),
  ]) {
    for (const num of taskNumsIn(text)) nums.add(num);
    for (const [, kind, id] of text.matchAll(refPattern)) {
      const key = kind.toLowerCase();
      const set =
        key === "meeting" ? cited.source : cited[key as keyof typeof cited];
      if (!(key === "entry" && ownIds.has(id))) set.add(id.toLowerCase());
    }
  }
  for (const e of entries)
    if (bareId.test(e.sourceRef ?? ""))
      cited.source.add(String(e.sourceRef).toLowerCase());
  const take = (set: Set<string>, n: number) => [...set].sort().slice(0, n);
  const vis = memoryVisibility({ id: await docEffectiveOwnerId(ctx, doc) });
  const [tasks, meetings, comments, others] = await Promise.all([
    nums.size
      ? ctx.db
          .select()
          .from(s.task)
          .where(
            and(
              inArray(s.task.num, [...nums].sort((a, b) => a - b).slice(0, 10)),
              ne(s.task.status, "trash"),
              vis.canSeeTask(),
            ),
          )
      : [],
    cited.source.size
      ? ctx.db
          .select()
          .from(s.source)
          .where(inArray(s.source.id, take(cited.source, 5)))
      : [],
    cited.comment.size
      ? ctx.db
          .select({ comment: s.comment, num: s.task.num })
          .from(s.comment)
          .innerJoin(s.task, eq(s.task.id, s.comment.taskId))
          .where(
            and(
              inArray(s.comment.id, take(cited.comment, 5)),
              ne(s.task.status, "trash"),
              vis.canSeeTask(),
            ),
          )
      : [],
    cited.entry.size
      ? ctx.db
          .select({ entry: s.docEntry, slug: s.doc.slug })
          .from(s.docEntry)
          .innerJoin(s.doc, eq(s.doc.id, s.docEntry.docId))
          .where(
            and(
              inArray(s.docEntry.id, take(cited.entry, 5)),
              eq(s.docEntry.reviewState, "accepted"),
              vis.canSeeDoc(),
            ),
          )
      : [],
  ]);
  const entrySource = (e: typeof s.docEntry.$inferSelect, label: string) => ({
    ref: `entry:${e.id}`,
    kind: "entry" as const,
    at: e.at,
    label,
    content: [e.text, e.quote].filter(Boolean).join("\n"),
  });
  return [
    ...entries.map((e) => entrySource(e, e.source)),
    ...tasks
      .sort((a, b) => a.num - b.num)
      .map((t) => ({
        ref: `Z-${t.num}`,
        kind: "task" as const,
        at: t.updatedAt,
        label: `Z-${t.num} [${t.status}]`,
        content: `${t.title}\n${(t.body ?? "").slice(0, 2000)}`,
      })),
    ...meetings
      .sort((a, b) => a.id.localeCompare(b.id))
      .map((m) => ({
        ref: `source:${m.id}`,
        kind: "source" as const,
        at: m.occurredAt,
        label: m.title,
        content: m.text.slice(0, 6000),
      })),
    ...comments
      .sort((a, b) => a.comment.id.localeCompare(b.comment.id))
      .map(({ comment, num }) => ({
        ref: `comment:${comment.id}`,
        kind: "comment" as const,
        at: comment.createdAt,
        label: `Kommentar an Z-${num}`,
        content: comment.body.slice(0, 2000),
      })),
    ...others
      .sort((a, b) => a.entry.id.localeCompare(b.entry.id))
      .map(({ entry, slug }) =>
        entrySource(entry, `${entry.source} (in „${slug}“)`),
      ),
  ];
}

export async function runMemoryUpkeep(
  ctx: RunContext,
  options: { scheduled?: boolean; force?: boolean } = {},
) {
  const settings = await getMemorySettings(ctx);
  const day = workspaceDay(ctx);
  const hour = workspaceHour(ctx);
  const [prior] = await ctx.db
    .select()
    .from(s.memoryUpkeepRun)
    .where(eq(s.memoryUpkeepRun.dayBerlin, day));
  if (options.force && prior && factChecksPending(prior.summary))
    conflict(
      "Today's source checks are still running.",
      "Run it again once they have finished (factCheck.results), or tomorrow.",
    );
  const runPass =
    options.force ||
    (!prior && (!options.scheduled || hour >= settings.upkeepHourBerlin));
  const summary = runPass
    ? await upkeepPass(ctx, settings)
    : ((prior?.summary as UpkeepSummary | undefined) ?? null);
  if (runPass && summary) {
    if (prior)
      await ctx.db
        .update(s.memoryUpkeepRun)
        .set({ ranAt: stamp(ctx), summary })
        .where(eq(s.memoryUpkeepRun.id, prior.id));
    else
      await ctx.db
        .insert(s.memoryUpkeepRun)
        .values({ dayBerlin: day, ranAt: stamp(ctx), summary });
  }
  const digests =
    !options.scheduled || hour >= settings.digestHourBerlin
      ? await deliverDigests(ctx, settings, summary)
      : { digestsCreated: 0, digestOverflow: 0 };
  return { ran: runPass, dayBerlin: day, ...(summary ?? {}), ...digests };
}

type UpkeepSummary = Awaited<ReturnType<typeof upkeepPass>>;

/** Whether a day's queued source checks have not all counted a result yet. */
function factChecksPending(summary: Record<string, unknown>) {
  const check = (summary as Partial<UpkeepSummary>).factCheck;
  if (!check) return false;
  const done = Object.values(check.results).reduce((a, b) => a + b, 0);
  return done < check.queued;
}

async function upkeepPass(ctx: RunContext, settings: MemoryConfig) {
  const now = ctx.now.getTime();
  const nowIso = stamp(ctx);
  const rollout = Date.parse(settings.rolloutAt);
  const days = (n: number) => n * 86_400_000;

  // 1. Projects nobody touched go dormant: oldest first, a few per night.
  const projects = await ctx.db
    .select({
      project: s.project,
      exempt: sql<boolean>`exists (
        select 1 from ${s.task} t where t.project_id = ${s.project.id}
          and (t.status = 'doing' or (t.status not in ('done', 'trash') and t.due_on >= ${today(ctx)}))
      ) or exists (
        select 1 from ${s.project} c where c.parent_id = ${s.project.id}
          and c.archived_at is null and c.dormant_at is null
      )`,
    })
    .from(s.project)
    .where(and(isNull(s.project.archivedAt), isNull(s.project.dormantAt)));
  const dueToSleep = projects
    .filter(({ exempt }) => !exempt)
    .map(({ project }) => ({
      project,
      last: Math.max(
        Date.parse(project.lastActivityAt ?? project.createdAt),
        rollout,
      ),
    }))
    .filter(({ last }) => now - last > days(settings.projectDormantDays))
    .sort((a, b) => a.last - b.last);
  const dormantProjects: string[] = [];
  for (const { project } of dueToSleep.slice(0, upkeepCaps.dormant)) {
    await ctx.audit.update("project", project, { dormantAt: nowIso });
    await ctx.audit.flush(`Project ${project.slug} is dormant.`);
    dormantProjects.push(project.slug);
  }

  // 2. Pages past their review date get flagged, then fade after the grace.
  const pages = await ctx.db
    .select()
    .from(s.doc)
    .where(
      and(
        isNull(s.doc.archivedAt),
        eq(s.doc.draft, false),
        isNull(s.doc.fadedAt),
      ),
    );
  const dueToFlag = pages
    .filter((doc) => !doc.staleFlaggedAt)
    .map((doc) => ({
      doc,
      anchor: Date.parse(docFreshnessAnchor(doc, settings)),
    }))
    .filter(
      ({ doc, anchor }) => now - anchor > days(docReviewDays(doc, settings)),
    )
    .sort((a, b) => a.anchor - b.anchor);
  const staleFlagged: string[] = [];
  for (const { doc } of dueToFlag.slice(0, upkeepCaps.stale)) {
    await ctx.audit.update("doc", doc, { staleFlaggedAt: nowIso });
    await ctx.audit.flush(`Page ${doc.slug} needs a check.`);
    staleFlagged.push(doc.slug);
  }
  const dueToFade = pages
    .filter(
      (doc) =>
        doc.staleFlaggedAt &&
        now - Date.parse(doc.staleFlaggedAt) >=
          days(settings.staleFadeGraceDays),
    )
    .sort((a, b) =>
      String(a.staleFlaggedAt).localeCompare(String(b.staleFlaggedAt)),
    );
  const fadedPages: string[] = [];
  for (const doc of dueToFade.slice(0, upkeepCaps.faded)) {
    await ctx.audit.update("doc", doc, { fadedAt: nowIso });
    await ctx.audit.flush(`Page ${doc.slug} faded.`);
    fadedPages.push(doc.slug);
  }

  // 3. Drafts and suggestions nobody looked at expire (archived / resolved, never deleted).
  const cutoff = daysAfter(ctx.now, -settings.draftExpireDays).toISOString();
  const oldDrafts = await ctx.db
    .select()
    .from(s.doc)
    .where(
      and(
        eq(s.doc.draft, true),
        isNull(s.doc.archivedAt),
        lt(s.doc.createdAt, cutoff),
      ),
    );
  for (const draft of oldDrafts) {
    await ctx.audit.update("doc", draft, { archivedAt: nowIso });
    await ctx.audit.flush(`Draft page ${draft.slug} expired.`);
  }
  const oldSuggestions = await ctx.db
    .select()
    .from(s.docSuggestion)
    .where(
      and(
        isNull(s.docSuggestion.resolvedAt),
        lt(s.docSuggestion.createdAt, cutoff),
      ),
    );
  for (const suggestion of oldSuggestions) {
    await ctx.audit.update("doc_suggestion", suggestion, {
      resolvedAt: nowIso,
      resolution: "expired",
    });
    await ctx.audit.flush("Page suggestion expired.");
  }

  // 4. Links written before this feature, or before their target existed.
  const unlinked = await ctx.db
    .select({ id: s.doc.id })
    .from(s.doc)
    .where(
      and(
        isNull(s.doc.archivedAt),
        sql`(${s.doc.bodyMd} like '%[[%' or ${s.doc.standMd} like '%[[%')`,
        sql`not exists (select 1 from ${s.docLink} l where l.from_doc_id = ${s.doc.id})`,
      ),
    )
    .limit(200);
  for (const doc of unlinked) await syncDocLinks(ctx, doc.id);

  // 5. Checks that need no model.
  const live = and(
    isNull(s.doc.archivedAt),
    eq(s.doc.draft, false),
    isNull(s.doc.fadedAt),
  );
  const drifting = await ctx.db
    .select({ doc: s.doc, newer: count(s.docEntry.id) })
    .from(s.doc)
    .innerJoin(
      s.docEntry,
      and(
        eq(s.docEntry.docId, s.doc.id),
        eq(s.docEntry.reviewState, "accepted"),
        sql`${s.docEntry.createdAt} > coalesce(${s.doc.standUpdatedAt}, ${s.doc.createdAt})`,
      ),
    )
    .where(live)
    .groupBy(s.doc.id)
    .having(sql`count(${s.docEntry.id}) >= ${settings.standDriftEntries}`)
    .orderBy(desc(count(s.docEntry.id)))
    .limit(20);
  const oversized = await ctx.db
    .select({ slug: s.doc.slug })
    .from(s.doc)
    .where(
      and(
        live,
        or(
          sql`length(${s.doc.bodyMd}) > ${settings.oversizedDocChars}`,
          sql`length(coalesce(${s.doc.standMd}, '')) > ${settings.standMaxChars}`,
          sql`length(coalesce(${s.doc.agentNotes}, '')) > ${settings.agentNotesMaxChars}`,
        ),
      ),
    )
    .limit(20);
  const orphans = await ctx.db
    .select({ slug: s.doc.slug })
    .from(s.doc)
    .where(
      and(
        live,
        eq(s.doc.kind, "entity"),
        isNull(s.doc.projectId),
        isNull(s.doc.parentId),
        sql`not exists (select 1 from ${s.docLink} l where l.target_doc_id = ${s.doc.id})`,
      ),
    )
    .limit(20);
  const brokenLinks = await ctx.db
    .select({ doc: s.doc.slug, target: s.docLink.rawTarget })
    .from(s.docLink)
    .innerJoin(s.doc, eq(s.doc.id, s.docLink.fromDocId))
    .where(
      and(
        live,
        isNull(s.docLink.targetDocId),
        isNull(s.docLink.targetProjectId),
        isNull(s.docLink.targetTaskId),
      ),
    )
    .limit(20);
  // Trigram-indexed pairs; a pair someone already merged or kept apart is not proposed again.
  const nearDuplicates = resultRows<{
    a: string;
    b: string;
    similarity: number;
  }>(
    await ctx.db.execute(sql`
      select a.id as a, b.id as b, similarity(lower(a.title), lower(b.title))::float as similarity
      from doc a join doc b on lower(a.title) % lower(b.title) and a.id < b.id
      where a.archived_at is null and b.archived_at is null
        and not a.draft and not b.draft and a.faded_at is null and b.faded_at is null
        and similarity(lower(a.title), lower(b.title)) >= 0.65
        and not exists (
          select 1 from doc_suggestion x
          where x.resolution in ('dismissed', 'applied')
            and ((x.doc_id = a.id and x.merge_doc_id = b.id) or (x.doc_id = b.id and x.merge_doc_id = a.id))
        )
        and not exists (
          select 1 from doc_suggestion o
          where o.resolved_at is null
            and (o.doc_id in (a.id, b.id) or o.merge_doc_id in (a.id, b.id))
        )
        and not exists (
          select 1 from event r
          join event orig on orig.id = r.reverts_id
          where orig.op = 'doc.upkeep'
            and orig.changes @> jsonb_build_array(jsonb_build_object('entity', 'doc', 'id', a.id::text))
            and orig.changes @> jsonb_build_array(jsonb_build_object('entity', 'doc', 'id', b.id::text))
        )
      order by similarity desc limit 10`),
  );

  // 6. Reading and writing work: a model proposal after commit, or a task for an agent.
  const byId = new Map(pages.map((doc) => [doc.id, doc]));
  const model = memoryModelAvailable(memoryModel(ctx));
  let modelJobs = 0;
  let upkeepTasks = 0;
  const work = async (item: ModelWork) => {
    if (await hasOpenSuggestion(ctx, item.doc.id)) return;
    if (model && modelJobs < upkeepCaps.modelJobs) {
      modelJobs++;
      queueModelWork(ctx, item);
    } else if (await upkeepTask(ctx, item.doc, ...item.fallback)) upkeepTasks++;
  };
  for (const { doc } of drifting.slice(0, 5)) {
    const entries = await ctx.db
      .select({
        id: s.docEntry.id,
        at: s.docEntry.at,
        source: s.docEntry.source,
        text: s.docEntry.text,
      })
      .from(s.docEntry)
      .where(
        and(
          eq(s.docEntry.docId, doc.id),
          eq(s.docEntry.reviewState, "accepted"),
        ),
      )
      .orderBy(desc(s.docEntry.at))
      .limit(12);
    await work({
      job: "stand_refresh",
      doc,
      input: {
        slug: doc.slug,
        title: doc.title,
        standMd: doc.standMd,
        agentNotes: doc.agentNotes,
        entries,
        standMaxChars: settings.standMaxChars,
      },
      fallback: [
        `upkeep:stand:${doc.id}`,
        (translate) => [
          translate("wikiUpkeep.refreshTitle", { title: doc.title }),
          translate("wikiUpkeep.refreshBody", { slug: doc.slug }),
        ],
      ],
    });
  }
  const claimedMergeDocs = new Set<string>();
  let autoMergesRemaining = Math.max(
    0,
    autoMergeDailyCap - (await autoMergesToday(ctx)),
  );
  let mergeProposalsQueued = 0;
  for (const pair of nearDuplicates) {
    if (claimedMergeDocs.has(pair.a) || claimedMergeDocs.has(pair.b)) continue;
    const first = byId.get(pair.a);
    const second = byId.get(pair.b);
    if (!first || !second) continue;
    if (
      autoMergesRemaining > 0 &&
      (await tryDeterministicMerge(ctx, first.id, second.id))
    ) {
      autoMergesRemaining--;
      claimedMergeDocs.add(first.id);
      claimedMergeDocs.add(second.id);
      continue;
    }
    if (mergeProposalsQueued >= 3) continue;
    if (
      (await hasOpenSuggestion(ctx, first.id)) ||
      (await hasOpenSuggestion(ctx, second.id))
    )
      continue;
    const [primary, duplicate] =
      first.createdAt <= second.createdAt ? [first, second] : [second, first];
    const face = (doc: Doc) => ({
      slug: doc.slug,
      title: doc.title,
      standMd: doc.standMd,
      agentNotes: doc.agentNotes,
      bodyMd: doc.bodyMd.slice(0, 3000),
    });
    claimedMergeDocs.add(first.id);
    claimedMergeDocs.add(second.id);
    mergeProposalsQueued++;
    await work({
      job: "merge_proposal",
      doc: primary,
      duplicate,
      input: {
        primary: face(primary),
        secondary: face(duplicate),
        standMaxChars: settings.standMaxChars,
      },
      fallback: [
        `upkeep:dup:${primary.id}:${duplicate.id}`,
        (translate) => [
          translate("wikiUpkeep.duplicateTitle", {
            first: primary.title,
            second: duplicate.title,
          }),
          translate("wikiUpkeep.duplicateBody", {
            first: primary.slug,
            second: duplicate.slug,
          }),
        ],
      ],
    });
  }

  // 7. Facts against their sources: a page changed since its last check, or
  // flagged and not checked since, stays due until a check finishes, however
  // long ago it changed. Pages waiting on a person or without sources are
  // counted, not capped.
  const agentsConnected = await hasConnectedAgent(ctx);
  const checkDue = (doc: Doc) =>
    doc.standMd &&
    (!doc.factCheckedAt ||
      doc.updatedAt > doc.factCheckedAt ||
      staleFlagged.includes(doc.slug) ||
      (doc.staleFlaggedAt && doc.factCheckedAt < doc.staleFlaggedAt));
  let factChecksQueued = 0;
  let factChecksHandedOff = 0;
  let factChecksUnchecked = 0;
  let factChecksWithoutSources = 0;
  for (const doc of pages
    .filter(checkDue)
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))) {
    if (await hasOpenSuggestion(ctx, doc.id)) continue;
    const sources = await factSources(ctx, doc);
    if (!sources.length) {
      factChecksWithoutSources++;
      continue;
    }
    if (factChecksQueued + factChecksHandedOff >= upkeepCaps.factChecks) {
      factChecksUnchecked++;
      continue;
    }
    const item: ModelWork = {
      job: "fact_check",
      doc,
      input: {
        slug: doc.slug,
        title: doc.title,
        standMd: doc.standMd,
        agentNotes: doc.agentNotes,
        sources,
        standMaxChars: settings.standMaxChars,
      },
      fallback: [
        `upkeep:check:${doc.id}`,
        (translate) => [
          translate("wikiUpkeep.factsTitle", { title: doc.title }),
          translate("wikiUpkeep.factsBody", { slug: doc.slug }),
        ],
      ],
    };
    if (model) {
      factChecksQueued++;
      queueModelWork(ctx, item);
    } else if (agentsConnected) {
      if (await upkeepTask(ctx, doc, ...item.fallback)) factChecksHandedOff++;
    } else factChecksUnchecked++;
  }

  // 8. Open tasks that look like each other, by the task measure
  // (similar.ts): titles at least 0.6 alike and not told apart by their
  // labels ("Protokoll 3" and "Protokoll 4" are different work).
  await trigramFloor(ctx.db, workThresholds);
  const duplicateTasks = resultRows<{
    a: number;
    aTitle: string;
    b: number;
    bTitle: string;
    similarity: number;
  }>(
    await ctx.db.execute(sql`
      select a.num as a, a.title as "aTitle", b.num as b, b.title as "bTitle",
        similarity(lower(a.title), lower(b.title))::float as similarity
      from task a join task b on lower(a.title) % lower(b.title) and a.num < b.num
      where a.status not in ('done', 'trash') and b.status not in ('done', 'trash')
        and similarity(lower(a.title), lower(b.title)) >= ${workThresholds.title}
      order by similarity desc limit 20`),
  )
    .filter((pair) => !differentLabels(pair.aTitle, pair.bTitle))
    .slice(0, 5)
    .map((pair) => ({
      ...pair,
      similarity: Number(pair.similarity.toFixed(2)),
    }));

  return {
    dormantProjects,
    dormantWaiting: Math.max(0, dueToSleep.length - dormantProjects.length),
    staleFlagged,
    staleWaiting: Math.max(0, dueToFlag.length - staleFlagged.length),
    fadedPages,
    fadeWaiting: Math.max(0, dueToFade.length - fadedPages.length),
    expiredDrafts: oldDrafts.length,
    expiredSuggestions: oldSuggestions.length,
    linksBackfilled: unlinked.length,
    lint: {
      staleStand: drifting.map(({ doc }) => doc.slug),
      nearDuplicates: nearDuplicates.map((pair) => ({
        a: byId.get(pair.a)?.slug ?? pair.a,
        b: byId.get(pair.b)?.slug ?? pair.b,
        similarity: Number(pair.similarity.toFixed(2)),
      })),
      brokenLinks,
      orphans: orphans.map((row) => row.slug),
      oversized: oversized.map((row) => row.slug),
    },
    modelJobs,
    upkeepTasks,
    factCheck: {
      queued: factChecksQueued,
      handedToAgents: factChecksHandedOff,
      unchecked: factChecksUnchecked,
      withoutSources: factChecksWithoutSources,
      note: factChecksUnchecked
        ? formatNoticeEntry(
            {
              kind: "fact_checks_waiting",
              count: factChecksUnchecked,
              hasWorker: Boolean(model || agentsConnected),
            },
            "en",
          )
        : null,
      // Filled in as the queued checks finish (writeFactCheck).
      results: {
        supported: 0,
        proposed: 0,
        flagged: 0,
        discarded: 0,
        failed: 0,
      },
    },
    duplicateTasks,
  };
}

/** Whether an agent other than Zack KI can pick up upkeep work: it has a live token. */
async function hasConnectedAgent(ctx: RunContext) {
  const [row] = await ctx.db
    .select({ id: s.actor.id })
    .from(s.actor)
    .innerJoin(s.apiToken, eq(s.apiToken.actorId, s.actor.id))
    .where(
      and(
        eq(s.actor.kind, "agent"),
        isNull(s.actor.disabledAt),
        isNull(s.actor.removedAt),
        isNull(s.apiToken.revokedAt),
        sql`not ${aiIdentity}`,
      ),
    )
    .limit(1);
  return Boolean(row);
}

/** At most one digest per person and day, at most 15 lines; what does not fit is counted, not dropped. */
async function deliverDigests(
  ctx: RunContext,
  settings: MemoryConfig,
  summary: UpkeepSummary | null,
) {
  const day = workspaceDay(ctx);
  const humans = await ctx.db
    .select()
    .from(s.actor)
    .where(and(eq(s.actor.kind, "human"), isNull(s.actor.disabledAt)));
  const workspaceOwner = humans.find((h) => h.role === "owner") ?? humans[0];
  const since = daysAfter(ctx.now, -1).toISOString();
  let digestsCreated = 0;
  let digestOverflow = 0;
  for (const person of humans) {
    const [done] = await ctx.db
      .select({ id: s.memoryDigest.id })
      .from(s.memoryDigest)
      .where(
        and(
          eq(s.memoryDigest.actorId, person.id),
          eq(s.memoryDigest.dayBerlin, day),
        ),
      );
    if (done) continue;
    const vis = memoryVisibility(person);
    const owns =
      person.id === workspaceOwner?.id
        ? or(eq(s.doc.ownerId, person.id), isNull(s.doc.ownerId))
        : eq(s.doc.ownerId, person.id);
    const take = digestMaxLines + 1;
    const [suggestions, drafts, stale, unbacked, dormant] = await Promise.all([
      ctx.db
        .select({
          id: s.docSuggestion.id,
          slug: s.doc.slug,
          title: s.doc.title,
          author: s.actor.handle,
          merge: s.docSuggestion.mergeDocId,
          correction: s.docSuggestion.correction,
        })
        .from(s.docSuggestion)
        .innerJoin(s.doc, eq(s.doc.id, s.docSuggestion.docId))
        .innerJoin(s.actor, eq(s.actor.id, s.docSuggestion.authorId))
        .where(
          and(
            vis.canSeeDoc(),
            eq(s.docSuggestion.recipientId, person.id),
            isNull(s.docSuggestion.resolvedAt),
            isNull(s.doc.archivedAt),
          ),
        )
        // The night's corrections first, then the newest.
        .orderBy(
          sql`${s.docSuggestion.correction} is null`,
          desc(s.docSuggestion.createdAt),
        )
        .limit(take),
      ctx.db
        .select({
          slug: s.doc.slug,
          title: s.doc.title,
          author: s.actor.handle,
        })
        .from(s.doc)
        .innerJoin(s.actor, eq(s.actor.id, s.doc.createdBy))
        .where(
          and(
            vis.canSeeDoc(),
            owns,
            eq(s.doc.draft, true),
            isNull(s.doc.archivedAt),
          ),
        )
        .orderBy(desc(s.doc.createdAt))
        .limit(take),
      ctx.db
        .select()
        .from(s.doc)
        .where(
          and(
            vis.canSeeDoc(),
            owns,
            isNotNull(s.doc.staleFlaggedAt),
            isNull(s.doc.fadedAt),
            isNull(s.doc.archivedAt),
            eq(s.doc.draft, false),
          ),
        )
        .orderBy(s.doc.staleFlaggedAt)
        .limit(take),
      // What the source check could not back, until the page changes.
      ctx.db
        .select({ slug: s.doc.slug, title: s.doc.title, flag: s.doc.factFlag })
        .from(s.doc)
        .where(
          and(
            vis.canSeeDoc(),
            owns,
            isNotNull(s.doc.factFlag),
            gte(s.doc.factCheckedAt, s.doc.updatedAt),
            isNull(s.doc.archivedAt),
          ),
        )
        .orderBy(desc(s.doc.factCheckedAt))
        .limit(take),
      person.id === workspaceOwner?.id
        ? ctx.db
            .select({ slug: s.project.slug, name: s.project.name })
            .from(s.project)
            .where(and(vis.canSeeProject(), gte(s.project.dormantAt, since)))
            .limit(take)
        : [],
    ]);
    const personLanguage = await languageOfActor(ctx.db, person);
    const candidates: Omit<s.MemoryDigestLine, "id">[] = [
      ...suggestions.map((row) => {
        const data: s.MemoryDigestLineData = row.correction
          ? {
              kind: "doc_correction",
              title: row.title,
              source: row.correction.label,
            }
          : row.merge
            ? { kind: "doc_merge", title: row.title, author: row.author }
            : { kind: "doc_stand", title: row.title, author: row.author };
        return {
          kind: "doc_suggestion" as const,
          label: formatDigestLineData(data, personLanguage),
          data,
          ref: row.slug,
          actionId: row.id,
          // The whole change, so the digest can offer it in one click.
          ...(row.correction
            ? {
                correction: {
                  passage: row.correction.passage,
                  replacement: row.correction.replacement,
                  label: row.correction.label,
                  quote: row.correction.quote,
                },
              }
            : {}),
        };
      }),
      ...drafts.map((row) => {
        const data: s.MemoryDigestLineData = {
          kind: "doc_draft",
          title: row.title,
          author: row.author,
        };
        return {
          kind: "doc_draft" as const,
          label: formatDigestLineData(data, personLanguage),
          data,
          ref: row.slug,
          actionId: row.slug,
        };
      }),
      ...stale.map((doc) => {
        const days = Math.max(
          1,
          Math.floor(
            (ctx.now.getTime() - Date.parse(docFreshnessAnchor(doc))) /
              86_400_000,
          ),
        );
        const data: s.MemoryDigestLineData = {
          kind: "stale_doc",
          title: doc.title,
          days,
        };
        return {
          kind: "stale_doc" as const,
          label: formatDigestLineData(data, personLanguage),
          data,
          ref: doc.slug,
          actionId: doc.slug,
        };
      }),
      ...unbacked.map((doc) => {
        const data: s.MemoryDigestLineData = {
          kind: "fact_flag",
          title: doc.title,
          flag: doc.flag ?? "",
        };
        return {
          kind: "fact_flag" as const,
          label: formatDigestLineData(data, personLanguage),
          data,
          ref: doc.slug,
          actionId: `fact:${doc.slug}`,
        };
      }),
      ...dormant.map((project) => {
        const data: s.MemoryDigestLineData = {
          kind: "dormant_project",
          name: project.name,
          days: settings.projectDormantDays,
        };
        return {
          kind: "dormant_project" as const,
          label: formatDigestLineData(data, personLanguage),
          data,
          ref: project.slug,
          actionId: project.slug,
        };
      }),
      ...(person.id === workspaceOwner?.id && summary?.lint.brokenLinks[0]
        ? [
            (() => {
              const data: s.MemoryDigestLineData = {
                kind: "broken_links",
                count: summary.lint.brokenLinks.length,
                doc: summary.lint.brokenLinks[0].doc,
              };
              return {
                kind: "lint" as const,
                label: formatDigestLineData(data, personLanguage),
                data,
                ref: summary.lint.brokenLinks[0].doc,
                actionId: `broken:${summary.lint.brokenLinks[0].doc}`,
              };
            })(),
          ]
        : []),
      // Near-duplicate open tasks: one line for the workspace owner.
      ...(person.id === workspaceOwner?.id && summary?.duplicateTasks?.[0]
        ? [
            (() => {
              const data: s.MemoryDigestLineData = {
                kind: "task_duplicates",
                pairs: summary.duplicateTasks.slice(0, 3).map((pair) => ({
                  a: pair.a,
                  b: pair.b,
                  title: pair.bTitle.slice(0, 40),
                })),
                more: Math.max(0, summary.duplicateTasks.length - 3),
              };
              return {
                kind: "task_duplicates" as const,
                label: formatDigestLineData(data, personLanguage),
                data,
                ref: `Z-${summary.duplicateTasks[0].a}`,
                actionId: `tasks:${summary.duplicateTasks.map((pair) => `${pair.a}-${pair.b}`).join(",")}`,
              };
            })(),
          ]
        : []),
    ];
    if (!candidates.length) continue;
    // What the night's source check found leads; the rest keeps its order.
    const rank = (line: (typeof candidates)[number]) =>
      line.correction ? 0 : line.kind === "fact_flag" ? 1 : 2;
    candidates.sort((a, b) => rank(a) - rank(b));
    const fits = candidates.length <= digestMaxLines;
    const shown = candidates.slice(
      0,
      fits ? digestMaxLines : digestMaxLines - 1,
    );
    const hidden = candidates.length - shown.length;
    const lines: s.MemoryDigestLine[] = shown.map((line) => ({
      ...line,
      id: `${line.kind}:${line.actionId}`,
    }));
    if (hidden > 0) {
      digestOverflow += hidden;
      const countText = `${hidden}${candidates.length > digestMaxLines + 1 ? "+" : ""}`;
      const moreData: s.MemoryDigestLineData = {
        kind: "more",
        count: countText,
      };
      lines.push({
        id: "more",
        kind: "more",
        label: formatDigestLineData(moreData, personLanguage),
        data: moreData,
        ref: "",
        actionId: "more",
      });
    }
    const digest = await ctx.audit.insert("memory_digest", {
      actorId: person.id,
      dayBerlin: day,
      lines,
      summaryText: lines.map((line) => `• ${line.label}`).join("\n"),
    });
    // Each digest lists what is open now, so it replaces the older cards.
    for (const older of await ctx.db
      .select()
      .from(s.inboxItem)
      .where(
        and(
          eq(s.inboxItem.actorId, person.id),
          eq(s.inboxItem.kind, "memory_digest"),
        ),
      ))
      await ctx.audit.remove("inbox_item", older);
    await ctx.audit.insert("inbox_item", {
      actorId: person.id,
      kind: "memory_digest",
      memoryDigestId: digest.id,
      title: formatDigestTitle(shown.length, personLanguage),
    });
    await ctx.audit.flush(`Daily memory digest for @${person.handle}.`);
    digestsCreated++;
  }
  return { digestsCreated, digestOverflow };
}

const docUpkeep = defineOp({
  name: "doc.upkeep",
  summary: "Run the nightly memory upkeep now.",
  kind: "write",
  mcp: "code-only",
  input: z.strictObject({
    force: z.boolean().optional().describe("Run again today."),
  }),
  async handler(ctx, { force }) {
    human(ctx);
    return runMemoryUpkeep(ctx, { force: !!force });
  },
});

// ---- Intake of old knowledge under review ----

const importFactSchema = z.strictObject({
  doc: slug.optional(),
  title: title.max(140).optional(),
  project: projectRef.optional(),
  kind: z.enum(["note", "decision", "learning", "correction"]).optional(),
  ...verlaufFields,
  at: z.string().trim().max(64).optional(),
  confidence: z.number().min(0).max(1),
  standMd: z.string().optional(),
});

const importStandSchema = z.strictObject({
  doc: slug.optional(),
  title: title.max(140).optional(),
  standMd: z.string(),
  reason: z.string().trim().max(300).optional(),
});

const importTaskSchema = z.strictObject({
  title: title.max(120),
  body: z.string().max(800).optional(),
  project: projectRef.optional(),
  dueOn: date.optional(),
});

function factTime(raw: string | undefined, fallback: string) {
  if (!raw) return fallback;
  if (/^\d{4}-\d{2}-\d{2}$/.test(raw)) return `${raw}T12:00:00.000Z`;
  const parsed = Date.parse(raw);
  return Number.isFinite(parsed) ? new Date(parsed).toISOString() : fallback;
}

function matchKey(text: string) {
  return text
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9]+/g, " ")
    .trim();
}

/**
 * An import item's doc that names no page makes a new one, unless pages on
 * that subject exist (longer slugs, or the project of that slug): then the
 * batch is refused with those pages, as doc.create refuses a near-duplicate.
 */
async function noSubjectTwin(ctx: RunContext, slug: string) {
  const vis = memoryVisibility(ctx.actor);
  const pages = await ctx.db
    .select({ slug: s.doc.slug, title: s.doc.title })
    .from(s.doc)
    .leftJoin(s.project, eq(s.project.id, s.doc.projectId))
    .where(
      and(
        vis.canSeeDoc(),
        isNull(s.doc.archivedAt),
        or(sql`${s.doc.slug} like ${`${slug}-%`}`, eq(s.project.slug, slug)),
      ),
    )
    .orderBy(s.doc.slug)
    .limit(5);
  if (pages.length)
    conflict(
      `doc "${slug}" names no page, but pages on that subject exist: ${pages.map((p) => `${p.slug} ("${p.title}")`).join(", ")}. Nothing imported.`,
      "Use the fitting slug as doc; a new page only with title and no doc.",
    );
}

class ImportPreview extends Error {
  constructor(readonly result: unknown) {
    super("Import preview");
  }
}

type ImportInput = {
  label: string;
  sourceId?: string;
  minConfidence: number;
  items: z.output<typeof importFactSchema>[];
  standSuggestions: z.output<typeof importStandSchema>[];
  tasks: z.output<typeof importTaskSchema>[];
};

async function applyMemoryImport(ctx: RunContext, input: ImportInput) {
  const settings = await getMemorySettings(ctx);
  const now = stamp(ctx);
  const stats: s.MemoryImportStats = {
    total: input.items.length,
    filed: 0,
    droppedDuplicates: 0,
    lowConfidence: 0,
    draftPages: 0,
    matchedPages: 0,
    standSuggestions: 0,
    draftTasks: 0,
  };
  const sidecar: s.MemoryImportSidecarItem[] = [];
  const batch = await ctx.audit.insert("memory_import", {
    actorId: ctx.actor.id,
    label: input.label,
    sourceId: input.sourceId ?? null,
    stats,
    sidecar,
  });
  const byKey = new Map<string, Doc>();
  const matched = new Set<string>();
  const pages = new Map<
    string,
    { slug: string; title: string; draft: boolean; entries: number }
  >();
  const seenFacts = new Set<string>();

  const target = async (spec: {
    doc?: string;
    title?: string;
    project?: string;
    entityType?: string;
    standMd?: string;
  }) => {
    const name = spec.title ?? spec.doc;
    if (!name) validation("Each item needs doc or title.");
    const key = spec.doc ? `slug:${spec.doc}` : `title:${matchKey(name)}`;
    const cached = byKey.get(key);
    if (cached) return cached;
    let doc = spec.doc ? await resolveDocBySlugOrAlias(ctx, spec.doc) : null;
    if (!doc) {
      const dup = await findDuplicateDoc(ctx, {
        title: name,
        standMd: spec.standMd,
      });
      if (dup)
        [doc] = await ctx.db.select().from(s.doc).where(eq(s.doc.id, dup.id));
    }
    if (doc?.archivedAt) doc = null;
    if (!doc && spec.doc) await noSubjectTwin(ctx, spec.doc);
    if (doc) {
      if (doc.importId !== batch.id) matched.add(doc.id);
    } else {
      const project = spec.project ? await getProject(ctx, spec.project) : null;
      checkDocPatch(ctx, { title: name, standMd: spec.standMd }, settings);
      doc = await insertMemoryDoc(
        ctx,
        {
          slug: await freeDocSlug(ctx, spec.doc ?? name),
          title: name,
          kind: "entity",
          entityType: spec.entityType ?? null,
          projectId: project?.id ?? null,
          standMd: spec.standMd ?? null,
          bodyMd: "",
          importId: batch.id,
        },
        settings,
        { draft: true },
      );
      stats.draftPages++;
    }
    byKey.set(key, doc);
    return doc;
  };

  for (const item of input.items) {
    guardMemoryText(ctx, {
      text: item.text,
      source: item.source,
      sourceRef: item.sourceRef,
      quote: item.quote,
      saidBy: item.saidBy,
    });
    if (item.confidence < input.minConfidence) {
      stats.lowConfidence++;
      sidecar.push({
        doc: item.doc,
        title: item.title,
        text: item.text,
        source: item.source,
        at: item.at,
        confidence: item.confidence,
        reason: `confidence ${item.confidence} < ${input.minConfidence}`,
      });
      continue;
    }
    const doc = await target(item);
    const fact = `${doc.id}:${matchKey(item.text)}`;
    if (!seenFacts.size) {
      // Facts already on the touched pages; loaded lazily per page below.
    }
    if (seenFacts.has(fact)) {
      stats.droppedDuplicates++;
      continue;
    }
    const [existing] = await ctx.db
      .select({ id: s.docEntry.id })
      .from(s.docEntry)
      .where(
        and(
          eq(s.docEntry.docId, doc.id),
          inArray(s.docEntry.reviewState, ["accepted", "pending"]),
          sql`lower(trim(${s.docEntry.text})) = lower(trim(${item.text}))`,
        ),
      )
      .limit(1);
    seenFacts.add(fact);
    if (existing) {
      stats.droppedDuplicates++;
      continue;
    }
    await ctx.audit.insert("doc_entry", {
      docId: doc.id,
      at: factTime(item.at, now),
      kind: item.kind ?? "note",
      text: item.text,
      source: item.source,
      sourceRef: item.sourceRef ?? null,
      quote: item.quote ?? null,
      saidBy: item.saidBy ?? null,
      confidence: item.confidence,
      reviewState: "pending",
      importId: batch.id,
      actorId: ctx.actor.id,
    });
    stats.filed++;
    const page = pages.get(doc.slug);
    pages.set(doc.slug, {
      slug: doc.slug,
      title: doc.title,
      draft: doc.draft,
      entries: (page?.entries ?? 0) + 1,
    });
  }

  for (const proposal of input.standSuggestions) {
    const doc = await target(proposal);
    if (doc.importId === batch.id) continue;
    await createDocSuggestion(
      ctx,
      doc,
      { standMd: proposal.standMd },
      proposal.reason ?? `Import: ${input.label}`,
      { importId: batch.id },
    );
    stats.standSuggestions = (stats.standSuggestions ?? 0) + 1;
  }

  const taskNums: number[] = [];
  // A full pile or work that is already open (createTask looks first, so an
  // import sent again finds its own drafts): not filed, said in the result.
  const notFiled: { title: string; for: string }[] = [];
  const alreadyThere: string[] = [];
  for (const t of input.tasks) {
    let task: Awaited<ReturnType<typeof createTask>>;
    try {
      task = await createTask(
        ctx,
        { ...t, weight: "easy", status: "draft" },
        input.sourceId ? { id: input.sourceId, draft: true } : undefined,
        {},
      );
    } catch (error) {
      if (error instanceof DraftCeiling)
        notFiled.push({ title: t.title, for: error.who });
      else if (error instanceof AlreadyThere)
        alreadyThere.push(alreadyThereNote(t.title, error));
      else throw error;
      continue;
    }
    await ctx.audit.update("task", task, { importId: batch.id });
    taskNums.push(task.num);
    stats.draftTasks = (stats.draftTasks ?? 0) + 1;
  }
  const held = notFiled.length ? notFiledNote(notFiled) : undefined;
  if (held) stats.heldBackTasks = notFiled.length;

  if (input.sourceId) {
    const [source] = await ctx.db
      .select()
      .from(s.source)
      .where(eq(s.source.id, input.sourceId));
    if (source) {
      const { heldBack: _, ...meta } = source.meta ?? {};
      await ctx.audit.update("source", source, {
        meta: {
          ...meta,
          awaitingIntake: false,
          importId: batch.id,
          ...(held ? { heldBack: held } : {}),
        },
      });
    }
  }
  stats.matchedPages = matched.size;
  await ctx.audit.update("memory_import", batch, { stats, sidecar });
  for (const doc of byKey.values()) await syncDocLinks(ctx, doc.id);
  return {
    importId: batch.id,
    label: input.label,
    stats,
    sidecarCount: sidecar.length,
    pages: [...pages.values()],
    tasks: taskNums,
    ...(held ? { heldBack: held } : {}),
    ...(alreadyThere.length ? { alreadyThere } : {}),
  };
}

const docImport = defineOp({
  name: "doc.import",
  summary: "Import facts for review, as one revertable batch.",
  kind: "write",
  mcp: "code-only",
  input: z.strictObject({
    label: z.string().trim().min(1).max(120),
    sourceId: recordId.optional(),
    dryRun: z.boolean().optional(),
    minConfidence: z.number().min(0).max(1).optional().describe("Default 0.7."),
    items: z.array(importFactSchema).max(1000).default([]),
    standSuggestions: z.array(importStandSchema).max(50).optional(),
    tasks: z.array(importTaskSchema).max(50).optional(),
  }),
  async handler(ctx, input) {
    const batch: ImportInput = {
      label: input.label,
      sourceId: input.sourceId,
      minConfidence: input.minConfidence ?? 0.7,
      items: input.items,
      standSuggestions: input.standSuggestions ?? [],
      tasks: input.tasks ?? [],
    };
    if (
      !batch.items.length &&
      !batch.standSuggestions.length &&
      !batch.tasks.length
    )
      validation(
        "Supply items, standSuggestions or tasks.",
        `Example: ${docImportExample()}`,
      );
    if (input.dryRun) {
      try {
        await ctx.db.transaction(async (db) => {
          const audit = new Audit(db, {
            actorId: ctx.actor.id,
            via: ctx.via,
            at: stamp(ctx),
            op: "doc.import",
          });
          throw new ImportPreview(
            await applyMemoryImport({ ...ctx, db, audit }, batch),
          );
        });
      } catch (error) {
        if (error instanceof ImportPreview)
          return {
            dryRun: true,
            ...(error.result as Awaited<ReturnType<typeof applyMemoryImport>>),
          };
        throw error;
      }
    }
    const result = await applyMemoryImport(ctx, batch);
    const event = await ctx.audit.flush(
      `Imported knowledge batch "${input.label}".`,
    );
    if (event)
      await ctx.db
        .update(s.memoryImport)
        .set({ eventId: event.id })
        .where(eq(s.memoryImport.id, result.importId));
    return { dryRun: false, ...result };
  },
});

const docImportList = defineOp({
  name: "doc.import_list",
  summary: "List import batches by page.",
  kind: "read",
  mcp: "code-only",
  input: z.strictObject({
    importId: recordId.optional(),
    includeReverted: z.boolean().optional(),
    limit,
  }),
  async handler(ctx, { importId, includeReverted, limit }) {
    const vis = memoryVisibility(ctx.actor);
    const batches = await ctx.db
      .select({
        id: s.memoryImport.id,
        createdAt: s.memoryImport.createdAt,
        label: s.memoryImport.label,
        sourceId: s.memoryImport.sourceId,
        // Revert the whole batch with history.revert on this event.
        eventId: s.memoryImport.eventId,
        actor: s.actor.handle,
        stats: s.memoryImport.stats,
        sidecar: s.memoryImport.sidecar,
        revertedAt: s.memoryImport.revertedAt,
      })
      .from(s.memoryImport)
      .innerJoin(s.actor, eq(s.actor.id, s.memoryImport.actorId))
      .where(
        and(
          importId ? eq(s.memoryImport.id, importId) : undefined,
          includeReverted ? undefined : isNull(s.memoryImport.revertedAt),
        ),
      )
      .orderBy(desc(s.memoryImport.createdAt))
      .limit(limit ?? 20);
    if (!batches.length) return [];
    const ids = batches.map((b) => b.id);
    const [entries, suggestions, tasks] = await Promise.all([
      ctx.db
        .select({
          id: s.docEntry.id,
          importId: s.docEntry.importId,
          docSlug: s.doc.slug,
          docTitle: s.doc.title,
          docDraft: s.doc.draft,
          docStandMd: s.doc.standMd,
          at: s.docEntry.at,
          kind: s.docEntry.kind,
          text: s.docEntry.text,
          source: s.docEntry.source,
          quote: s.docEntry.quote,
          saidBy: s.docEntry.saidBy,
          confidence: s.docEntry.confidence,
          reviewState: s.docEntry.reviewState,
        })
        .from(s.docEntry)
        .innerJoin(s.doc, eq(s.doc.id, s.docEntry.docId))
        .where(and(inArray(s.docEntry.importId, ids), vis.canSeeDoc()))
        .orderBy(s.doc.title, desc(s.docEntry.at)),
      ctx.db
        .select({
          id: s.docSuggestion.id,
          importId: s.docSuggestion.importId,
          docSlug: s.doc.slug,
          docTitle: s.doc.title,
          standMd: s.docSuggestion.standMd,
          reason: s.docSuggestion.reason,
          resolvedAt: s.docSuggestion.resolvedAt,
          resolution: s.docSuggestion.resolution,
        })
        .from(s.docSuggestion)
        .innerJoin(s.doc, eq(s.doc.id, s.docSuggestion.docId))
        .where(and(inArray(s.docSuggestion.importId, ids), vis.canSeeDoc())),
      ctx.db
        .select({
          importId: s.task.importId,
          num: s.task.num,
          title: s.task.title,
          status: s.task.status,
          project: s.project.slug,
        })
        .from(s.task)
        .leftJoin(s.project, eq(s.project.id, s.task.projectId))
        .where(and(inArray(s.task.importId, ids), vis.canSeeTask())),
    ]);
    return batches.map((batch) => {
      const byPage = new Map<
        string,
        {
          slug: string;
          title: string;
          draft: boolean;
          standMd: string | null;
          pendingCount: number;
          entries: typeof entries;
          suggestions: typeof suggestions;
        }
      >();
      const pageOf = (
        slug: string,
        title: string,
        draft = false,
        standMd: string | null = null,
      ) => {
        const page = byPage.get(slug) ?? {
          slug,
          title,
          draft,
          standMd,
          pendingCount: 0,
          entries: [],
          suggestions: [],
        };
        byPage.set(slug, page);
        return page;
      };
      for (const e of entries.filter((e) => e.importId === batch.id)) {
        const page = pageOf(e.docSlug, e.docTitle, e.docDraft, e.docStandMd);
        if (e.reviewState === "pending") page.pendingCount++;
        page.entries.push(e);
      }
      for (const sg of suggestions.filter((sg) => sg.importId === batch.id)) {
        const page = pageOf(sg.docSlug, sg.docTitle);
        if (!sg.resolvedAt) page.pendingCount++;
        page.suggestions.push(sg);
      }
      const list = [...byPage.values()];
      return {
        ...batch,
        pendingTotal: list.reduce((sum, page) => sum + page.pendingCount, 0),
        pages: list,
        tasks: tasks.filter((t) => t.importId === batch.id),
      };
    });
  },
});

async function getBatch(ctx: OpContext, importId: string) {
  const [batch] = await ctx.db
    .select()
    .from(s.memoryImport)
    .where(eq(s.memoryImport.id, importId));
  const row = found(batch, "Import batch");
  if (row.revertedAt) conflict("This import batch has already been reverted.");
  return row;
}

const docImportReview = defineOp({
  name: "doc.import_review",
  summary: "Review a batch page by page.",
  kind: "write",
  mcp: "code-only",
  input: z.strictObject({
    importId: recordId,
    doc: slug,
    decision: z.enum(["accept_all", "reject_all", "accept", "reject", "edit"]),
    entryId: recordId.optional(),
    text: z.string().trim().min(1).optional(),
  }),
  async handler(ctx, { importId, doc: docSlug, decision, entryId, text }) {
    human(ctx);
    await getBatch(ctx, importId);
    const doc = await getDoc(ctx, docSlug);
    const now = stamp(ctx);
    const review = { reviewedBy: ctx.actor.id, reviewedAt: now };
    if (decision === "accept_all" || decision === "reject_all") {
      const accept = decision === "accept_all";
      const [pending, suggestions] = await Promise.all([
        ctx.db
          .select()
          .from(s.docEntry)
          .where(
            and(
              eq(s.docEntry.importId, importId),
              eq(s.docEntry.docId, doc.id),
              eq(s.docEntry.reviewState, "pending"),
            ),
          ),
        ctx.db
          .select()
          .from(s.docSuggestion)
          .where(
            and(
              eq(s.docSuggestion.importId, importId),
              eq(s.docSuggestion.docId, doc.id),
              isNull(s.docSuggestion.resolvedAt),
            ),
          ),
      ]);
      // A draft its review already rejected (archived) stays rejected.
      const ownDraft =
        doc.draft && doc.importId === importId && !doc.archivedAt;
      if (!pending.length && !suggestions.length && !(ownDraft && accept))
        conflict("Nothing from this batch is waiting on this page.");
      for (const entry of pending)
        await ctx.audit.update("doc_entry", entry, {
          reviewState: accept ? "accepted" : "rejected",
          ...review,
        });
      // A Stand suggestion is decided by the person whose inbox it is in.
      const mine = suggestions.filter((sg) => sg.recipientId === ctx.actor.id);
      for (const suggestion of mine)
        await resolveDocSuggestion(ctx, suggestion, accept);
      if (ownDraft)
        await ctx.audit.update(
          "doc",
          doc,
          accept
            ? {
                draft: false,
                verifiedAt: now,
                verifiedBy: ctx.actor.id,
                ownerId: doc.ownerId ?? ctx.actor.id,
              }
            : { archivedAt: now },
        );
      await syncDocLinks(ctx, doc.id);
      return {
        importId,
        doc: doc.slug,
        decision,
        updated: pending.length + mine.length,
        leftForOwner: suggestions.length - mine.length,
      };
    }
    if (!entryId) validation("Pass entryId for accept, reject or edit.");
    if (decision === "edit" && !text) validation("Pass text to edit a fact.");
    const [entry] = await ctx.db
      .select()
      .from(s.docEntry)
      .where(
        and(
          eq(s.docEntry.id, entryId),
          eq(s.docEntry.importId, importId),
          eq(s.docEntry.docId, doc.id),
          eq(s.docEntry.reviewState, "pending"),
        ),
      );
    await ctx.audit.update("doc_entry", found(entry, "Pending imported fact"), {
      reviewState: decision === "reject" ? "rejected" : "accepted",
      ...review,
      ...(decision === "edit" && text ? { text } : {}),
    });
    await syncDocLinks(ctx, doc.id);
    return { importId, doc: doc.slug, decision, entryId };
  },
});

/**
 * Reverts a batch without deleting anything: its facts are marked reverted,
 * open suggestions closed, applied Stand changes unwound unless someone
 * edited the field since, its draft pages archived and its draft tasks trashed.
 */
export async function revertImportBatch(ctx: RunContext, importId: string) {
  const batch = await getBatch(ctx, importId);
  if (ctx.actor.kind !== "human") forbidden("A human must revert an import.");
  if (ctx.actor.role !== "owner" && batch.actorId !== ctx.actor.id)
    forbidden("Only the importer or the workspace owner can revert an import.");
  const now = stamp(ctx);
  const touched = new Set<string>();
  const entries = await ctx.db
    .select()
    .from(s.docEntry)
    .where(
      and(
        eq(s.docEntry.importId, importId),
        ne(s.docEntry.reviewState, "reverted"),
      ),
    );
  for (const entry of entries) {
    touched.add(entry.docId);
    await ctx.audit.update("doc_entry", entry, { reviewState: "reverted" });
  }
  const suggestions = await ctx.db
    .select()
    .from(s.docSuggestion)
    .where(eq(s.docSuggestion.importId, importId));
  const keptLaterEdits: string[] = [];
  for (const suggestion of suggestions) {
    if (!suggestion.resolvedAt) {
      await ctx.audit.update("doc_suggestion", suggestion, {
        resolvedAt: now,
        resolvedBy: ctx.actor.id,
        resolution: "reverted",
      });
      continue;
    }
    if (suggestion.resolution !== "applied") continue;
    const [doc] = await ctx.db
      .select()
      .from(s.doc)
      .where(eq(s.doc.id, suggestion.docId));
    if (!doc) continue;
    const undo: Partial<typeof s.doc.$inferInsert> = {};
    for (const key of Object.keys(suggestion.base) as (keyof DocPatch)[]) {
      const applied =
        key === "standSources"
          ? (suggestion.standSources ?? [])
          : suggestion[key];
      if (JSON.stringify(doc[key] ?? null) === JSON.stringify(applied ?? null))
        Object.assign(undo, { [key]: suggestion.base[key] ?? null });
      else keptLaterEdits.push(`${doc.slug}.${key}`);
    }
    if (Object.keys(undo).length) {
      const updated = await ctx.audit.update("doc", doc, {
        ...undo,
        updatedBy: ctx.actor.id,
        updatedAt: new Date(
          Math.max(ctx.now.getTime(), Date.parse(doc.updatedAt) + 1),
        ).toISOString(),
      });
      await versionDoc(ctx, updated);
      touched.add(doc.id);
    }
  }
  let trashedTasks = 0;
  for (const task of await ctx.db
    .select()
    .from(s.task)
    .where(and(eq(s.task.importId, importId), ne(s.task.status, "trash")))) {
    await ctx.audit.update("task", task, {
      status: "trash",
      trashedAt: now,
      updatedAt: now,
    });
    trashedTasks++;
  }
  let archivedDocs = 0;
  for (const doc of await ctx.db
    .select()
    .from(s.doc)
    .where(and(eq(s.doc.importId, importId), isNull(s.doc.archivedAt)))) {
    await ctx.audit.update("doc", doc, { archivedAt: now });
    archivedDocs++;
  }
  await ctx.audit.update("memory_import", batch, {
    revertedAt: now,
    revertedBy: ctx.actor.id,
  });
  for (const docId of touched) await syncDocLinks(ctx, docId);
  return {
    importId,
    revertedEntries: entries.length,
    archivedDocs,
    closedSuggestions: suggestions.length,
    trashedTasks,
    keptLaterEdits,
  };
}

export const memoryOps = [
  docRemember,
  docVerify,
  docUpkeep,
  docSettings,
  docImport,
  docImportList,
  docImportReview,
] as const;
