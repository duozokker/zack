import {
  and,
  count,
  desc,
  eq,
  gt,
  gte,
  inArray,
  isNotNull,
  isNull,
  lt,
  lte,
  ne,
  notInArray,
  or,
  sql,
} from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import { readAgentPage } from "../agent-page.ts";
import {
  type AreaState,
  areaEntities,
  areaIds,
  namespaceArea,
} from "../area-definitions.ts";
import {
  assertAreaCanChange,
  readAreas,
  requireEnabled,
  visibleManifest,
} from "../areas.ts";
import type { ManifestEntry } from "../contract.ts";
import { writeTransaction } from "../db/index.ts";
import {
  requireRecordChange,
  visibleRecordFields,
} from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { remainingTime } from "../deadline.ts";
import { conflict, forbidden, found, OpError, validation } from "../errors.ts";
import { meetingRecord, publicSnapshot } from "../events.ts";
import { waitingCards, waitingCount } from "../inbox-cards.ts";
import {
  languageOfActor,
  resolvedActorLanguage,
  workspaceLanguage,
} from "../language.ts";
import { renderManual } from "../manual.ts";
import { eventVisible, liveMeeting } from "../meetings/visibility.ts";
import { writingRules } from "../rules.ts";
import { runOutputReaders, snapshotRunIdentity } from "../run-fields.ts";
import { fieldLimits } from "../text-limits.ts";
import {
  checkTimeChange,
  isTimeOwner,
  personalTimeEntities,
  personalTimeFilter,
  settings,
} from "../time/access.ts";
import { checkProjectBudgets } from "../time/budgets.ts";
import { iso, range, timeBound, timezone } from "../time/calendar.ts";
import { protectTime } from "../time/deletion.ts";
import { assertCurrencyChangeSafe } from "../time/master.ts";
import { sweepTimeGuardrails } from "../time/preferences.ts";
import { searchPortfolio } from "./assets.ts";
import { listInbox } from "./collaboration.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import { portfolioDependencies } from "./delete-portfolio.ts";
import {
  actorRef,
  datetime,
  daysAfter,
  getActor,
  getProject,
  getTask,
  limit,
  notify,
  owner,
  projectRef,
  recordId,
  searchLike,
  stamp,
  taskRef,
  today,
} from "./fields.ts";
import {
  historyAudience,
  visibleAreaEvents,
  visibleBallotEvent,
  visiblePinEvent,
} from "./history-audience.ts";
import { sweepIdeas } from "./ideas.ts";
import { keyFacts, touchesKeys } from "./key-history.ts";
import { expireKeyLeases } from "./keys.ts";
import { revertImportBatch, runMemoryUpkeep } from "./memory.ts";
import {
  buildPrimeBrief,
  docEffectiveOwnerId,
  searchMemory,
  syncDocLinks,
} from "./memory-core.ts";
import { discoverableDoc, memoryVisibility } from "./memory-visibility.ts";
import { currentWriteActor, publicActor } from "./people.ts";
import { renamePortfolioProject } from "./portfolio-evidence.ts";
import { validateRef } from "./portfolio-fields.ts";
import { validateDocPlacement, validateProjectParent } from "./projects.ts";
import { recordDays, recordSql } from "./records.ts";
import { visibleRequestEvent } from "./request-access.ts";
import { effectiveActionPolicy } from "./request-policy.ts";
import { expireCredentials } from "./request-secrets.ts";
import {
  assignedHandoffs,
  availableHandoffs,
  requestBriefing,
  sweepRequests,
} from "./requests.ts";
import { sweepRoutines } from "./routines.ts";
import { expireRuns } from "./runs.ts";
import { searchPassages } from "./search-passages.ts";
import {
  listTasks,
  moveDraft,
  requireBigTaskDowngradeHuman,
  settleDraft,
  transition,
} from "./tasks.ts";
import { wakeGuidance } from "./wake-status.ts";

const recordCreator = alias(s.actor, "record_creator");
const recordAssignee = alias(s.actor, "record_assignee");

const primeCheckpoint = "prime.checkpoint";
/** How many names a per-turn hook gets at most. */
export const primeNameLimit = 500;

const prime = (getManifest: () => readonly ManifestEntry[]) =>
  defineOp({
    name: "prime",
    summary:
      "Load my manual, my work and an optional project/topic/task brief.",
    kind: "read",
    input: z.strictObject({
      since: z
        .union([z.literal("last"), datetime])
        .optional()
        .describe("Last briefing or ISO timestamp."),
      project: projectRef.optional(),
      topic: z.string().trim().min(1).max(160).optional(),
      task: taskRef.optional(),
      maxTokens: z
        .number()
        .int()
        .min(200)
        .max(2000)
        .optional()
        .describe("Brief cap, default 2000."),
      names: z
        .boolean()
        .optional()
        .describe("List project, person, agent, asset, page names too."),
    }),
    async handler(ctx, { since, project, topic, task, maxTokens, names }) {
      // The brief only reads, so it is built outside the workspace write lock.
      const brief =
        (project || topic || task !== undefined) &&
        (await readAreas(ctx.db)).wiki
          ? await buildPrimeBrief(ctx, { project, topic, task, maxTokens })
          : undefined;
      const snapshot = async (db: RunContext["db"]) => {
        const areas = await readAreas(db);
        const now = ctx.clock?.() ?? ctx.now;
        const at = now.toISOString();
        const [checkpoint] = await db
          .select({ id: s.event.id, at: s.event.at, after: s.event.after })
          .from(s.event)
          .where(
            and(
              eq(s.event.entity, "actor"),
              eq(s.event.entityId, ctx.actor.id),
              eq(s.event.op, primeCheckpoint),
            ),
          )
          .limit(1);
        const persists =
          !ctx.readonly && (!checkpoint || new Date(checkpoint.at) <= now);
        // A removed person has no valid credential left: say so before saying the actor is disabled.
        if (persists && ctx.revalidateCredential)
          await currentWriteActor(ctx, db);
        else {
          const current = await db.query.actor.findFirst({
            where: eq(s.actor.id, ctx.actor.id),
          });
          if (!current || current.disabledAt)
            forbidden("This actor is disabled or no longer exists.");
        }
        const from = since === "last" ? checkpoint?.at : since;
        const seen = checkpoint?.after?.seen;
        const recent =
          from &&
          or(
            gt(s.event.at, from),
            since === "last"
              ? and(
                  eq(s.event.at, from),
                  Array.isArray(seen) && seen.length
                    ? notInArray(s.event.id, seen)
                    : undefined,
                )
              : undefined,
          );
        const taskChanges = db
          .select({
            at: s.event.at,
            op: s.event.op,
            entity: s.event.entity,
            ref: sql<string>`coalesce(
          case when ${s.event.entity} = 'idea' then 'I-' || coalesce(${s.event.after}->>'num', ${s.event.before}->>'num') else null end,
          'Z-' || coalesce(${s.event.after}->>'num', ${s.event.before}->>'num'),
          ${s.event.after}->>'slug', ${s.event.before}->>'slug', ${s.event.entityId}::text
        )`,
          })
          .from(s.event)
          .where(
            and(
              recent || undefined,
              lte(s.event.at, at),
              ne(s.event.op, primeCheckpoint),
              visibleBallotEvent,
              visibleAreaEvents(areas),
              visiblePinEvent(ctx.actor.id),
              visibleRequestEvent(ctx),
              eventVisible(ctx.actor.ownerId ?? ctx.actor.id),
            ),
          )
          .orderBy(desc(s.event.at), desc(s.event.createdAt))
          .limit(21);
        const todayDate = today(ctx);
        const [
          tasks,
          inbox,
          projects,
          changes,
          atBoundary,
          openIdeas,
          runningExps,
        ] = await Promise.all([
          listTasks({ ...ctx, db }, { mine: true, limit: 21 }),
          // The same cards the person's pile shows; records never count.
          listInbox({ ...ctx, db }, { includeAllKinds: true }).then((rows) => ({
            cards: waitingCards(rows),
            count: waitingCount(rows),
          })),
          db
            .select({
              slug: s.project.slug,
              name: s.project.name,
              tier: s.project.tier,
              focus: s.project.focus,
              statusText: s.project.statusText,
              statusAt: s.project.statusAt,
            })
            .from(s.project)
            .where(
              and(isNull(s.project.archivedAt), isNull(s.project.dormantAt)),
            )
            .orderBy(s.project.sort, s.project.name),
          from ? taskChanges : [],
          db
            .select({ id: s.event.id })
            .from(s.event)
            .where(
              and(
                eq(s.event.at, at),
                ne(s.event.op, primeCheckpoint),
                visibleBallotEvent,
                visiblePinEvent(ctx.actor.id),
                visibleRequestEvent(ctx),
                eventVisible(ctx.actor.ownerId ?? ctx.actor.id),
              ),
            ),
          areas.ideas
            ? db
                .select({ stage: s.idea.stage })
                .from(s.idea)
                .where(
                  and(
                    isNull(s.idea.archivedAt),
                    eq(s.idea.draft, false),
                    inArray(s.idea.stage, ["funke", "auswahl", "validierung"]),
                  ),
                )
            : [],
          areas.ideas
            ? db
                .select({ dueOn: s.experiment.dueOn })
                .from(s.experiment)
                .where(eq(s.experiment.state, "laeuft"))
            : [],
        ]);
        // A checkpoint is private reading metadata. It has no audit changes or SSE notification.
        const after = { seen: atBoundary.map(({ id }) => id) };
        if (persists) {
          if (ctx.deadline) {
            remainingTime(ctx.deadline);
            ctx.deadline.onWriteStart?.();
          }
          if (checkpoint) {
            await db
              .update(s.event)
              .set({ at, after })
              .where(eq(s.event.id, checkpoint.id));
          } else {
            await db.insert(s.event).values({
              at,
              op: primeCheckpoint,
              via: ctx.via,
              entity: "actor",
              entityId: ctx.actor.id,
              changes: [],
              after,
              summary: "",
            });
          }
        }
        const takeovers = await db
          .select({
            task: s.task.num,
            by: s.task.assigneeId,
            at: s.task.assignmentTakenAt,
          })
          .from(s.task)
          .where(
            and(
              ne(s.task.status, "trash"),
              and(
                isNotNull(s.task.assignmentTakenAt),
                eq(s.task.assignedBy, ctx.actor.id),
              ),
            ),
          )
          .orderBy(desc(s.task.assignmentTakenAt))
          .limit(10);
        const [requests, handoffs, availableNeeds, actionPolicy] =
          ctx.actor.kind === "agent"
            ? await Promise.all([
                requestBriefing({ ...ctx, now, db }),
                assignedHandoffs({ ...ctx, now, db }),
                availableHandoffs({ ...ctx, now, db }),
                effectiveActionPolicy({ ...ctx, now, db }),
              ])
            : [[], [], []];
        const { "run-task": runPolicy, ...humanActionPolicy } =
          actionPolicy ?? {};
        return {
          ...(takeovers.length ? { takeovers } : {}),
          ...(actionPolicy
            ? {
                actionPolicy: {
                  ...humanActionPolicy,
                  ...(areas.runner ? { "run-task": runPolicy } : {}),
                },
                wait: "After request.ask, start zack request wait <id> --until-answered in the background. For all addressed changes, use zack wait --since last.",
              }
            : {}),
          ...(requests.length ? { requests: requests.slice(0, 20) } : {}),
          ...(requests.length > 20 ? { moreRequests: true } : {}),
          ...(handoffs.length ? { handoffs: handoffs.slice(0, 20) } : {}),
          ...(handoffs.length > 20 ? { moreHandoffs: true } : {}),
          ...(availableNeeds.length
            ? { availableNeeds: availableNeeds.slice(0, 10) }
            : {}),
          ...(availableNeeds.length > 10 ? { moreAvailableNeeds: true } : {}),
          recipientLanguage: await languageOfActor(
            db,
            ctx.actor.ownerId ?? ctx.actor,
          ),
          areas: areaIds.filter((area) => areas[area]),
          actor: publicActor(
            ctx.actor,
            areas.time && (await isTimeOwner({ ...ctx, db })),
          ),
          tasks: tasks
            .slice(0, 20)
            .map(
              ({
                num,
                title,
                status,
                project,
                priority,
                blocker,
                stand,
                clarifications,
              }) => ({
                num,
                title,
                status,
                project,
                priority,
                blocker,
                stand,
                clarifications,
              }),
            ),
          ...(tasks.length > 20 ? { moreTasks: true } : {}),
          inbox: inbox.cards.reduce<Record<string, number>>(
            (counts, card) => {
              const { kind } = card.rows[0];
              counts[kind] = (counts[kind] ?? 0) + 1;
              return counts;
            },
            // Waiting cards past the listing's limit, of any kind.
            inbox.count > inbox.cards.length
              ? { more: inbox.count - inbox.cards.length }
              : {},
          ),
          projects,
          ...(brief ? { brief } : {}),
          ...(areas.ideas
            ? {
                ideen: {
                  active: openIdeas.length,
                  validating: openIdeas.filter((i) => i.stage === "validierung")
                    .length,
                  runningExperiments: runningExps.length,
                  overdueExperiments: runningExps.filter(
                    (e) => e.dueOn !== null && e.dueOn < todayDate,
                  ).length,
                  note: "Ideenbörse operations: idea.list, experiment.list and playbook.list.",
                },
              }
            : {}),
          ...(since
            ? {
                changes: changes.slice(0, 20).map((change) => ({
                  ...change,
                  at: new Date(change.at).toISOString(),
                })),
                changesSince: from ? new Date(from).toISOString() : null,
                moreChanges: changes.length > 20,
              }
            : {}),
          // A scoped prime comes mid-session, after the manual: it returns
          // the brief asked for and where the manual is, so every client,
          // including one built before this, prints the brief.
          ...(ctx.actor.kind === "agent" && brief
            ? { manualFrom: "prime without project, topic or task" }
            : ctx.actor.kind === "agent"
              ? {
                  manual: await agentManual(
                    { ...ctx, now, db },
                    {
                      areas,
                      getManifest,
                      tasks,
                      waiting: inbox.count,
                      answers: requests.length,
                      handoffs: handoffs.length,
                      projects,
                    },
                  ),
                }
              : {}),
          ...(names ? { names: await knownNames({ ...ctx, db }, areas) } : {}),
          writingRules,
          ...(areas.asse
            ? {
                portfolio:
                  "Portfolio operations: asset.overview and asset.map.",
              }
            : {}),
          skill: { name: "skill", path: "/skills/zack/SKILL.md" },
        };
      };
      return writeTransaction(ctx.db, snapshot, ctx.deadline);
    },
  });

/**
 * Platforms that bring this agent's person's meetings with something in
 * them: a connection that is on, and a meeting of theirs that arrived through
 * it with text. A connection alone says nothing about this person's calls.
 */
async function recordedBy(ctx: OpContext) {
  const rows = await ctx.db
    .selectDistinct({ provider: s.meeting.provider })
    .from(s.meeting)
    .innerJoin(
      s.meetingConnection,
      and(
        eq(s.meetingConnection.provider, s.meeting.provider),
        eq(s.meetingConnection.enabled, true),
      ),
    )
    .where(
      and(
        eq(s.meeting.ownerId, ctx.actor.ownerId ?? ctx.actor.id),
        inArray(s.meeting.provider, ["google", "slack"]),
        ne(s.meeting.state, "empty"),
        liveMeeting,
      ),
    );
  return rows
    .map(({ provider }) => provider)
    .filter((provider) => provider === "google" || provider === "slack")
    .sort();
}

/** The agent's manual (manual.ts) for this workspace as it is now. */
async function agentManual(
  ctx: OpContext,
  live: {
    areas: AreaState;
    getManifest: () => readonly ManifestEntry[];
    tasks: Awaited<ReturnType<typeof listTasks>>;
    waiting: number;
    answers: number;
    handoffs: number;
    projects: { slug: string; name: string }[];
  },
) {
  const visible = visibleManifest([...live.getManifest()], live.areas);
  const names = new Set(visible.map(({ name }) => name));
  const [person] = ctx.actor.ownerId
    ? await ctx.db
        .select({
          name: s.actor.name,
          handle: s.actor.handle,
          language: s.actor.language,
        })
        .from(s.actor)
        .where(eq(s.actor.id, ctx.actor.ownerId))
    : [];
  return renderManual({
    maintenance: await wakeGuidance(ctx),
    handle: ctx.actor.handle,
    name: ctx.actor.name,
    person: person
      ? { ...person, language: await languageOfActor(ctx.db, person) }
      : null,
    recordedBy: live.areas.meetings ? await recordedBy(ctx) : [],
    now: ctx.now,
    tz: timezone(ctx),
    has: (operation) => names.has(operation),
    hasField: (operation, field) =>
      !!visible.find(({ name }) => name === operation)?.input.properties?.[
        field
      ],
    areas: new Set(areaIds.filter((area) => live.areas[area])),
    team: live.areas.wiki ? await readAgentPage(ctx.db, ctx.actor) : null,
    tasks: live.tasks.slice(0, 20),
    moreTasks: live.tasks.length > 20,
    waiting: live.waiting,
    answers: live.answers,
    handoffs: live.handoffs,
    projects: live.projects,
  });
}

/**
 * What Zack knows by name, for a hook that notices them in a prompt: open
 * projects, people, the other agents, assets and wiki pages (areas that are
 * on), each with the reference that opens it. An agent is named like a
 * person, so a note that hands work to one can be resolved. At most
 * primeNameLimit; pages last, most recently changed first.
 */
async function knownNames(ctx: OpContext, areas: AreaState) {
  const [projects, people, assets, pages, workspace] = await Promise.all([
    ctx.db
      .select({ name: s.project.name, ref: s.project.slug })
      .from(s.project)
      .where(isNull(s.project.archivedAt))
      .orderBy(s.project.sort, s.project.name),
    ctx.db
      .select({
        name: s.actor.name,
        handle: s.actor.handle,
        kind: s.actor.kind,
        language: s.actor.language,
      })
      .from(s.actor)
      .where(
        and(
          ne(s.actor.id, ctx.actor.id),
          isNull(s.actor.disabledAt),
          isNull(s.actor.removedAt),
        ),
      )
      .orderBy(s.actor.kind, s.actor.name),
    areas.asse
      ? ctx.db
          .select({ name: s.asset.title, ref: s.asset.id })
          .from(s.asset)
          .where(isNull(s.asset.archivedAt))
          .orderBy(desc(s.asset.createdAt))
          .limit(primeNameLimit)
      : [],
    areas.wiki
      ? ctx.db
          .select({ name: s.doc.title, ref: s.doc.slug })
          .from(s.doc)
          .where(discoverableDoc(memoryVisibility(ctx.actor)))
          .orderBy(desc(s.doc.updatedAt))
          .limit(primeNameLimit)
      : [],
    workspaceLanguage(ctx.db),
  ]);
  return [
    ...projects.map((row) => ({ ...row, kind: "project" as const })),
    ...people.map(({ name, handle, kind, language }) => ({
      name,
      kind: kind === "agent" ? ("agent" as const) : ("person" as const),
      ref: `@${handle}`,
      ...(kind === "human"
        ? { recipientLanguage: resolvedActorLanguage(language, workspace) }
        : {}),
    })),
    ...assets.map((row) => ({ ...row, kind: "asset" as const })),
    ...pages.map((row) => ({ ...row, kind: "page" as const })),
  ].slice(0, primeNameLimit);
}

const search = defineOp({
  name: "search",
  summary:
    "Search tasks, projects, pages, people, timeline and sources; passages carry source and date.",
  kind: "read",
  positional: ["query"],
  input: z.strictObject({
    query: z.string().trim().min(1).max(200).describe("Text to find."),
    includeArchived: z
      .boolean()
      .optional()
      .describe("Include dormant and archived."),
    project: projectRef.optional(),
    limit,
  }),
  async handler(ctx, { query, includeArchived, project, limit }) {
    const max = limit ?? 20;
    const ideaNum = /^(?:i-)?\d{1,10}$/i.test(query)
      ? Number(query.replace(/^i-/i, ""))
      : 0;
    const ideaIdCond =
      ideaNum > 0 && ideaNum <= 2147483647
        ? eq(s.idea.num, ideaNum)
        : sql`false`;
    const ideaTitle = searchLike(s.idea.title, query);
    const areas = await readAreas(ctx.db);
    const [memory, passages] = await Promise.all([
      searchMemory(ctx, { query, limit: max, includeArchived, project }),
      searchPassages(ctx, {
        query,
        project,
        includeArchived,
        wiki: areas.wiki,
      }),
    ]);
    // Ideas, portfolio and people belong to no project.
    const timelineTitle = searchLike(s.timelineEntry.title, query);
    const [ideas, portfolio, actors, timeline] = await Promise.all([
      project || !areas.ideas
        ? []
        : ctx.db
            .select({
              num: s.idea.num,
              title: s.idea.title,
              stage: s.idea.stage,
            })
            .from(s.idea)
            .where(
              and(
                includeArchived ? undefined : isNull(s.idea.archivedAt),
                eq(s.idea.draft, false),
                or(
                  ideaIdCond,
                  ideaTitle,
                  searchLike(s.idea.summary, query),
                  searchLike(s.idea.briefProblem, query),
                  searchLike(s.idea.briefSolution, query),
                  searchLike(s.idea.notesMd, query),
                ),
              ),
            )
            .orderBy(
              sql`case when ${ideaIdCond} then 0
                   when ${searchLike(s.idea.title, query, true)} then 1
                   when ${ideaTitle} then 2 else 3 end`,
              desc(s.idea.updatedAt),
              s.idea.num,
            )
            .limit(max),
      project || !areas.asse
        ? { assets: [], wins: [] }
        : searchPortfolio(ctx, query, max),
      project
        ? []
        : ctx.db
            .select({
              id: s.actor.id,
              handle: s.actor.handle,
              name: s.actor.name,
              kind: s.actor.kind,
              language: s.actor.language,
            })
            .from(s.actor)
            .where(
              and(
                isNull(s.actor.disabledAt),
                or(
                  searchLike(s.actor.handle, query.replace(/^@/, "")),
                  searchLike(s.actor.name, query),
                ),
              ),
            )
            .orderBy(s.actor.handle)
            .limit(max),
      // Meetings, calls, decisions and notes, on a project's timeline or on
      // none; a dormant or archived project's only with includeArchived.
      ctx.db
        .select({
          id: s.timelineEntry.id,
          at: s.timelineEntry.at,
          kind: s.timelineEntry.kind,
          title: s.timelineEntry.title,
          body: s.timelineEntry.body,
          project: s.project.slug,
        })
        .from(s.timelineEntry)
        .leftJoin(s.project, eq(s.project.id, s.timelineEntry.projectId))
        .where(
          and(
            ne(s.timelineEntry.kind, "done"),
            project ? eq(s.project.slug, project) : undefined,
            includeArchived
              ? undefined
              : and(isNull(s.project.archivedAt), isNull(s.project.dormantAt)),
            or(timelineTitle, searchLike(s.timelineEntry.body, query)),
          ),
        )
        .orderBy(
          sql`case when ${searchLike(s.timelineEntry.title, query, true)} then 0
                 when ${timelineTitle} then 1 else 2 end`,
          desc(s.timelineEntry.at),
        )
        .limit(max),
    ]);
    const actorIds = actors.map((a) => a.id);
    const openByActor = new Map<
      string,
      {
        count: number;
        tasks: {
          num: number;
          title: string;
          status: (typeof s.status.enumValues)[number];
          project: string | null;
        }[];
      }
    >();
    if (actorIds.length) {
      const assigned = await ctx.db
        .select({
          assigneeId: s.task.assigneeId,
          num: s.task.num,
          title: s.task.title,
          status: s.task.status,
          project: s.project.slug,
        })
        .from(s.task)
        .leftJoin(s.project, eq(s.task.projectId, s.project.id))
        .where(
          and(
            inArray(s.task.assigneeId, actorIds),
            inArray(s.task.status, [
              "doing",
              "todo",
              "review",
              "backlog",
              "draft",
            ]),
          ),
        )
        .orderBy(
          sql`case ${s.task.status}
            when 'doing' then 0
            when 'todo' then 1
            when 'review' then 2
            when 'backlog' then 3
            else 4 end`,
          desc(s.task.priority),
          s.task.num,
        );
      for (const row of assigned) {
        if (!row.assigneeId) continue;
        const bucket = openByActor.get(row.assigneeId) ?? {
          count: 0,
          tasks: [],
        };
        bucket.count += 1;
        if (bucket.tasks.length < 4) {
          bucket.tasks.push({
            num: row.num,
            title: row.title,
            status: row.status,
            project: row.project,
          });
        }
        openByActor.set(row.assigneeId, bucket);
      }
    }
    const workspace = actors.length ? await workspaceLanguage(ctx.db) : "en";
    const enrichedActors = actors.map(({ id, language, ...actor }) => {
      const bucket = openByActor.get(id);
      return {
        ...actor,
        recipientLanguage: resolvedActorLanguage(language, workspace),
        openCount: bucket?.count ?? 0,
        openTasks: bucket?.tasks ?? [],
      };
    });
    return {
      // The paragraphs that answer the query, with source and date; the
      // lists below name the records.
      passages,
      tasks: memory.tasks,
      projects: memory.projects,
      docs: areas.wiki ? memory.docs : [],
      ideas,
      ...portfolio,
      actors: enrichedActors,
      timeline,
    };
  },
});

const cursor = alias(s.event, "cursor");
/** The snapshot fields the history feed prints, so search finds what it shows. */
const historyTextKeys = [
  "title",
  "name",
  "statusText",
  "label",
  "sentence",
  "body",
  "text",
  "statement",
  "hypothesis",
  "result",
  "handle",
] as const;

/**
 * A meeting's records are not offered as a type filter: its history is
 * found with entityId (the meeting, or one of its proposals), and only for
 * its audience.
 */
const meetingRecords = areaEntities.meetings as readonly string[];
const historyEntities = s.entity.enumValues.filter(
  (entity) => !meetingRecords.includes(entity),
) as [Entity, ...Entity[]];
type Entity = (typeof s.entity.enumValues)[number];

function delegatedTaskOwner({
  op,
  actorId,
  before,
  after,
}: Pick<typeof s.event.$inferSelect, "op" | "actorId" | "before" | "after">) {
  const stand = after?.stand as s.Stand | undefined;
  if (!stand?.forOwnerId || stand.by !== actorId) return undefined;
  if (op === "task.stand" && stand.current) return stand.forOwnerId;
  // The hand-off inherits the agent's current Stand from the owner.
  if (
    op === "task.assign" &&
    before?.assigneeId === stand.forOwnerId &&
    (before?.stand as s.Stand | undefined)?.current
  )
    return stand.forOwnerId;
}

const historyList = defineOp({
  name: "history.list",
  summary: "Read the audit trail.",
  kind: "read",
  input: z.strictObject({
    query: z.string().trim().max(fieldLimits.historyQuery).optional(),
    lastWeek: z
      .boolean()
      .optional()
      .describe("Previous calendar week in the workspace timezone."),
    actor: actorRef.optional(),
    agentsOnly: z.boolean().optional(),
    project: projectRef.optional(),
    before: recordId.optional().describe("Event ID cursor."),
    from: timeBound
      .optional()
      .describe("Include events from this date or timestamp."),
    to: timeBound
      .optional()
      .describe("Include events up to this date or timestamp."),
    task: taskRef.optional(),
    entity: z.enum(historyEntities).optional(),
    entityId: recordId.optional().describe("Entity UUID."),
    limit,
  }),
  async handler(
    ctx,
    {
      actor,
      agentsOnly,
      project,
      before,
      from,
      to,
      task,
      entity,
      entityId,
      limit,
      query,
      lastWeek,
    },
  ) {
    const areas = await readAreas(ctx.db);
    const author = actor ? await getActor(ctx, actor, false) : undefined;
    const affectedTask = task ? await getTask(ctx, task) : undefined;
    const scope = project ? await getProject(ctx, project) : undefined;
    const bounds: { start?: number; end?: number } =
      from !== undefined || to !== undefined
        ? range(timezone(ctx), from, to)
        : {};
    const zone = ctx.tz ?? process.env.ZACK_TZ ?? "Europe/Berlin";
    const monday = sql`date_trunc('week', ${today(ctx)}::date::timestamp)`;
    const rows = await ctx.db
      .select({
        id: s.event.id,
        at: s.event.at,
        actor: s.actor.handle,
        actorName: s.actor.name,
        actorRemovedAt: s.actor.removedAt,
        actorId: s.event.actorId,
        actorKind: s.actor.kind,
        via: s.event.via,
        op: s.event.op,
        entity: s.event.entity,
        entityId: s.event.entityId,
        before: s.event.before,
        after: s.event.after,
        revertsId: s.event.revertsId,
        summary: s.event.summary,
        changes: s.event.changes,
        // Whether a later event reversed this one, whatever the filters hide:
        // a change from last week that was undone today is not undoable again.
        reverted: sql<boolean>`exists (
          select 1 from ${s.event} as undoing
          where undoing.reverts_id = ${s.event.id}
        )`,
      })
      .from(s.event)
      .leftJoin(s.actor, eq(s.actor.id, s.event.actorId))
      .where(
        and(
          ne(s.event.op, primeCheckpoint),
          lastWeek
            ? sql`${s.event.at} >= ((${monday} - interval '7 days') at time zone ${zone}) and ${s.event.at} < (${monday} at time zone ${zone})`
            : undefined,
          query
            ? or(
                ...[
                  s.event.summary,
                  s.event.op,
                  s.actor.name,
                  s.actor.handle,
                  // What the feed shows besides the summary: the names, titles
                  // and texts inside both snapshots.
                  ...[s.event.before, s.event.after].flatMap((snapshot) =>
                    historyTextKeys.map((key) => sql`${snapshot}->>${key}`),
                  ),
                ].map((field) => searchLike(field, query)),
              )
            : undefined,
          historyAudience(ctx, areas),
          author ? eq(s.event.actorId, author.id) : undefined,
          agentsOnly ? eq(s.actor.kind, "agent") : undefined,
          scope ? projectEvents(scope.id) : undefined,
          bounds.start !== undefined
            ? gte(s.event.at, iso(bounds.start))
            : undefined,
          bounds.end !== undefined
            ? lt(s.event.at, iso(bounds.end))
            : undefined,
          before
            ? sql`(${s.event.at}, ${s.event.createdAt}, ${s.event.id}) <
                (${ctx.db
                  .select({
                    at: cursor.at,
                    createdAt: cursor.createdAt,
                    id: cursor.id,
                  })
                  .from(cursor)
                  .where(
                    and(
                      eq(cursor.id, before),
                      visibleRequestEvent(ctx, cursor.changes),
                      eventVisible(ctx.actor.ownerId ?? ctx.actor.id, cursor),
                    ),
                  )})`
            : undefined,
          entity ? eq(s.event.entity, entity) : undefined,
          entityId ? eq(s.event.entityId, entityId) : undefined,
          await personalTimeFilter(ctx),
          affectedTask
            ? or(
                eq(s.event.entityId, affectedTask.id),
                ...[s.event.before, s.event.after].map((snapshot) =>
                  eq(sqlTaskId(snapshot), affectedTask.id),
                ),
              )
            : undefined,
        ),
      )
      .orderBy(desc(s.event.at), desc(s.event.createdAt), desc(s.event.id))
      .limit(limit ?? 100);
    const money = areas.time && (await isTimeOwner(ctx));
    const runIdentities = rows.map((row) =>
      row.entity === "agent_run"
        ? snapshotRunIdentity(row.after ?? row.before)
        : undefined,
    );
    const [facts, mayReadOutput] = await Promise.all([
      keyFacts(ctx.db, rows),
      runOutputReaders(
        ctx,
        runIdentities.filter((run) => run !== undefined),
      ),
    ]);
    return rows.map(({ before, after, changes: _changes, ...row }, i) => {
      const run = runIdentities[i];
      const outputReadable =
        row.entity !== "agent_run" || (!!run && mayReadOutput(run));
      const forOwnerId = delegatedTaskOwner({ ...row, before, after });
      return {
        ...row,
        ...(forOwnerId ? { forOwnerId } : {}),
        // Key events name what happened; none of them can be undone here.
        ...(facts[i] ? { keys: facts[i], undoable: false } : {}),
        ...((forOwnerId && ctx.actor.kind === "agent") ||
        (row.entity === "workspace_settings" && ctx.actor.role !== "owner") ||
        (row.entity === "actor" &&
          row.op === "language.set" &&
          row.entityId !== ctx.actor.id)
          ? { undoable: false }
          : {}),
        before: publicSnapshot(
          visibleRecordFields(areas, row.entity, before),
          money,
          row.entity,
          ctx.actor.id,
          outputReadable,
        ),
        after: publicSnapshot(
          visibleRecordFields(areas, row.entity, after),
          money,
          row.entity,
          ctx.actor.id,
          outputReadable,
        ),
      };
    });
  },
});

function projectEvents(id: string) {
  const snapshots = [s.event.before, s.event.after];
  return or(
    and(eq(s.event.entity, "project"), eq(s.event.entityId, id)),
    ...snapshots.map((snapshot) =>
      or(
        sql`${snapshot}->>'projectId' = ${id}`,
        and(
          eq(s.event.entity, "project"),
          sql`${snapshot}->>'parentId' = ${id}`,
        ),
      ),
    ),
    sql`exists (
      select 1 from ${s.task}
      where ${s.task.projectId} = ${id}
        and ${s.task.id}::text in (
          ${s.event.before}->>'taskId', ${s.event.after}->>'taskId',
          ${s.event.before}->>'fromId', ${s.event.after}->>'fromId',
          ${s.event.before}->>'toId', ${s.event.after}->>'toId'
        )
    )`,
  );
}

const sqlTaskId = (column: typeof s.event.before | typeof s.event.after) =>
  sql<string>`${column}->>'taskId'`;

// A project move may change the project of protected hours while preserving the
// client, task and every billing value. Undo has the same restriction.
async function sameClientProjectMove(
  ctx: RunContext,
  event: typeof s.event.$inferSelect,
  change: s.Change,
) {
  if (
    ctx.actor.kind !== "human" ||
    ctx.actor.role !== "owner" ||
    !change.before ||
    !change.after
  )
    return false;
  const from = change.before.projectId;
  const to = change.after.projectId;
  if (
    typeof from !== "string" ||
    typeof to !== "string" ||
    from === to ||
    Object.keys(change.before).some(
      (key) =>
        key !== "projectId" &&
        change.before?.[key] !== change.after?.[key] &&
        JSON.stringify(change.before?.[key]) !==
          JSON.stringify(change.after?.[key]),
    )
  )
    return false;
  const project = event.changes.find(
    ({ entity, id }) => entity === "project" && id === from,
  );
  if (!project?.before || project.after) return false;
  const target = await ctx.db.query.project.findFirst({
    where: eq(s.project.id, to),
  });
  return target && (project.before.clientId ?? null) === target.clientId;
}

const revert = defineOp({
  name: "history.revert",
  summary: "Reverse an audited change.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId.describe("Event ID.") }),
  async handler(ctx, { id }) {
    const [row] = await ctx.db
      .select({ event: s.event, author: s.actor.kind })
      .from(s.event)
      .leftJoin(s.actor, eq(s.event.actorId, s.actor.id))
      .where(
        and(
          eq(s.event.id, id),
          ne(s.event.op, primeCheckpoint),
          visiblePinEvent(ctx.actor.id),
          visibleRequestEvent(ctx),
          eventVisible(ctx.actor.ownerId ?? ctx.actor.id),
        ),
      );
    const { event, author } = found(row, "Event");
    if (ctx.actor.kind === "agent" && delegatedTaskOwner(event))
      forbidden("Only humans can undo a delegated task write.");
    // A meeting has its own delete; its records are not undone one by one.
    if (event.changes.some(meetingRecord))
      validation(
        "Ein Meeting wird nicht über den Verlauf rückgängig gemacht.",
        "Delete the meeting with meeting.delete instead.",
      );
    // The reversal is read by whoever could read what it reverses.
    ctx.audit.restrictTo(event.audience);
    // Approvals, access and disconnects belong to their owner on the Agents
    // page; history must not reopen or raise them.
    if (event.changes.some(({ entity }) => entity === "agent_connection"))
      forbidden(
        "Agent connections cannot be changed through history.",
        "Change or disconnect the agent under Agents.",
      );
    if (touchesKeys(event.changes))
      validation(
        "Key changes cannot be undone from history. Use the key operations instead: grant, revoke, set or restore.",
      );
    if (event.op === "doc.import" && event.entity === "memory_import") {
      // A batch is undone as a whole, without deleting anything.
      const outcome = await revertImportBatch(ctx, event.entityId);
      const result = await ctx.audit.flush(`Reverted ${event.op}.`, id, {
        entity: "memory_import",
        id: event.entityId,
      });
      if (!result) throw new Error("Missing revert audit record.");
      return { id: result.id, revertsId: id, ...outcome };
    }
    if (ctx.actor.kind === "agent")
      for (const change of event.changes) {
        if (change.entity !== "doc") continue;
        const [page] = await ctx.db
          .select({ draft: s.doc.draft, createdBy: s.doc.createdBy })
          .from(s.doc)
          .where(eq(s.doc.id, change.id));
        if (page && !(page.draft && page.createdBy === ctx.actor.id))
          forbidden(
            "Only a human can revert changes to a published page. Propose the old text with doc.update instead.",
          );
      }
    // An agent's change to a published page is taken back by the person the
    // page belongs to or a workspace owner, not by any colleague.
    if (
      ctx.actor.kind === "human" &&
      author === "agent" &&
      ctx.actor.role !== "owner"
    )
      for (const change of event.changes) {
        if (change.entity !== "doc") continue;
        const [page] = await ctx.db
          .select()
          .from(s.doc)
          .where(eq(s.doc.id, change.id));
        if (
          page &&
          !page.draft &&
          (await docEffectiveOwnerId(ctx, page)) !== ctx.actor.id
        )
          forbidden(
            "Only the page's owner or a workspace owner takes back an agent's change.",
            "Tell the page's owner, or reply on the change in the inbox.",
          );
      }
    if (
      ctx.actor.kind === "agent" &&
      (author !== "agent" ||
        event.changes.some((c) =>
          [
            "actor",
            "api_token",
            "project",
            "client",
            "removed_login",
            "worker",
            "invitation",
          ].includes(c.entity),
        ))
    ) {
      forbidden(
        "Agents may only revert agent changes outside actor and token management.",
      );
    }
    if (
      event.op === "history.revert" &&
      event.changes.some(
        (change) =>
          change.entity === "actor" &&
          change.before?.removedAt !== change.after?.removedAt,
      )
    )
      conflict(
        "Remove the person or agent again through the corresponding operation.",
      );
    const areas = await readAreas(ctx.db);
    const originArea = namespaceArea(event.op);
    if (originArea && originArea !== "core") requireEnabled(areas, originArea);
    for (const change of event.changes) {
      if (change.entity === "workspace_settings") owner(ctx);
      if (
        change.entity === "actor" &&
        change.before &&
        change.after &&
        change.before.language !== change.after.language &&
        change.id !== ctx.actor.id
      )
        forbidden("Only that person can reverse their language choice.");
      if (change.entity === "workspace_area") {
        owner(ctx);
        await assertAreaCanChange(
          ctx.db,
          String(change.before?.area),
          change.before?.enabled === true,
        );
      }
      await requireRecordChange(
        ctx.db,
        async () => areas,
        change.entity,
        change.before,
        change.after,
      );
    }
    if (event.op === "idea.round.delete") owner(ctx);
    if (
      event.op === "token.revoke" ||
      event.changes.every((change) => change.irreversible)
    )
      conflict(
        "This action permanently revoked access. Create a new token or register the device again.",
      );
    if (
      event.changes.some(
        (change) =>
          change.entity === "removed_login" ||
          change.entity === "invitation" ||
          (change.entity === "actor" &&
            (change.before ?? change.after)?.kind === "human" &&
            (change.before === null ||
              change.after === null ||
              change.before.removedAt !== change.after.removedAt)),
      )
    )
      owner(ctx);
    for (const change of event.changes) {
      if (change.entity !== "request" || change.irreversible) continue;
      const snapshot = change.after ?? change.before;
      if (
        ctx.actor.kind === "agent"
          ? event.actorId !== ctx.actor.id
          : snapshot?.ownerId !== ctx.actor.id
      )
        forbidden(
          "Only the request owner or original agent author can revert this change.",
        );
    }
    if (
      event.changes.some(
        (change) =>
          change.entity === "worker" ||
          (change.entity === "agent_run" &&
            (ctx.actor.kind !== "human" ||
              (change.before && change.after) ||
              (change.before ?? change.after)?.state === "running")),
      )
    )
      conflict(
        "Use run.cancel to stop active execution. Run history is kept for audit.",
      );
    if (event.op === "actor.provision")
      conflict(
        "A signed-in human's identity cannot be removed through history.",
      );
    if (
      event.changes.some(
        (change) =>
          change.entity === "source" &&
          change.before &&
          change.after &&
          (change.before.status !== change.after.status ||
            (change.before.kind === "voice" &&
              change.before.text !== change.after.text)),
      )
    )
      conflict(
        "Source processing cannot be reverted. Reject the drafts individually or use source.retry for a failed source.",
      );
    const money = await isTimeOwner(ctx);
    for (const change of event.changes) {
      if (change.irreversible) continue;
      // The AI budget and model choice are the owner's alone.
      if (["workspace_setting", "ai_tier"].includes(change.entity)) owner(ctx);
      if (change.entity === "time_entry") {
        if (!money && event.op === "time.rerate")
          forbidden("Ask the workspace owner to reverse a rate change.");
        if (
          !money ||
          (event.op !== "time.invoice" && event.op !== "time.uninvoice")
        ) {
          const config = await settings(ctx);
          if (!(await sameClientProjectMove(ctx, event, change))) {
            await checkTimeChange(ctx, change, config);
          }
        }
      }
      if (
        !money &&
        (["client", "time_settings"].includes(change.entity) ||
          (personalTimeEntities.includes(change.entity) &&
            (change.before ?? change.after)?.actorId !==
              (ctx.actor.ownerId ?? ctx.actor.id)) ||
          (change.entity === "time_week" &&
            ((event.op !== "time.submit" && event.op !== "time.copy_week") ||
              (change.before ?? change.after)?.actorId !==
                (ctx.actor.ownerId ?? ctx.actor.id))) ||
          (["actor", "project"].includes(change.entity) &&
            [
              "hourlyRateCents",
              "costRateCents",
              "dailyCapacityMinutes",
              "budgetCents",
            ].some(
              (field) =>
                (change.before?.[field] ?? null) !==
                (change.after?.[field] ?? null),
            )))
      )
        forbidden("Ask the workspace owner to reverse this change.");

      if (
        !money &&
        change.entity === "file" &&
        (change.before?.ownerOnly || change.after?.ownerOnly)
      )
        forbidden("Ask the workspace owner to reverse this export.");
      if (
        change.entity === "time_settings" &&
        typeof change.before?.currency === "string" &&
        change.before.currency !== change.after?.currency
      )
        await assertCurrencyChangeSafe(ctx, change.before.currency);
      if (
        !change.before &&
        (change.entity === "asset" || change.entity === "project")
      ) {
        const ref =
          change.entity === "asset"
            ? `asset:${change.id}`
            : `project:${change.after?.slug}`;
        const { links, wins } = await portfolioDependencies(ctx, [ref]);
        for (const link of links)
          await requireRecordChange(
            ctx.db,
            async () => areas,
            "portfolio_link",
            link,
          );
        for (const win of wins)
          await requireRecordChange(ctx.db, async () => areas, "win", win);
        if (links.length || wins.length)
          conflict("Remove dependent portfolio connections and wins first.");
      }
      if (change.entity === "file" && !change.before) {
        const [memo] = await ctx.db
          .select({ id: s.source.id })
          .from(s.source)
          .where(eq(s.source.voiceFileId, change.id));
        if (memo) conflict("The file is attached to a voice memo.");
      }
      if (
        change.entity === "task" &&
        change.before &&
        change.after?.weight === "big" &&
        change.before.weight !== "big"
      )
        requireBigTaskDowngradeHuman(ctx);
      if (change.entity === "idea_round") {
        if (!change.before && change.after) {
          const [round] = await ctx.db
            .select({ closedAt: s.ideaRound.closedAt })
            .from(s.ideaRound)
            .where(eq(s.ideaRound.id, change.id));
          if (round && !round.closedAt) {
            conflict(
              "An open voting round cannot be undone through history. Close the round instead.",
            );
          }
        }
        if (
          change.before &&
          change.after &&
          !change.before.closedAt &&
          change.after.closedAt
        ) {
          conflict(
            "A revealed voting round cannot be reopened through history.",
          );
        }
        if (change.before && !change.after && !change.before.closedAt) {
          const [openRound] = await ctx.db
            .select({ id: s.ideaRound.id })
            .from(s.ideaRound)
            .where(isNull(s.ideaRound.closedAt))
            .limit(1);
          if (openRound) {
            conflict(
              "Another voting round is already open. Close it before restoring an open round.",
            );
          }
        }
      }
      if (change.entity === "idea_round_vote") {
        const snap = change.before ?? change.after;
        const roundId = snap?.roundId ? String(snap.roundId) : null;
        if (roundId) {
          const [round] = await ctx.db
            .select()
            .from(s.ideaRound)
            .where(eq(s.ideaRound.id, roundId));
          if (round?.closedAt) {
            conflict(
              "Ballots of a revealed voting round cannot be changed through history.",
            );
          }
          if (round && Date.parse(round.endsAt) <= ctx.now.getTime()) {
            conflict(
              "Ballots of an expired voting round cannot be changed through history.",
            );
          }
          if (change.before && !change.after && round) {
            const [{ total }] = await ctx.db
              .select({ total: count() })
              .from(s.ideaRoundVote)
              .where(
                and(
                  eq(s.ideaRoundVote.roundId, roundId),
                  eq(s.ideaRoundVote.actorId, String(change.before.actorId)),
                ),
              );
            if (total >= round.votesEach) {
              conflict(
                `Cannot restore retracted ballot: voter already used all ${round.votesEach} votes in this round.`,
              );
            }
          }
        }
      }
      if (change.entity === "api_token" && change.before && !change.after)
        conflict("Revoked credentials cannot be restored. Create a new token.");
      if (change.entity !== "actor" && change.entity !== "api_token") continue;
      const snapshot = change.before ?? change.after;
      const actorId =
        change.entity === "actor" ? change.id : String(snapshot?.actorId);
      const [person] = await ctx.db
        .select()
        .from(s.actor)
        .where(eq(s.actor.id, actorId));
      if (
        change.entity === "actor" &&
        (change.before?.autonomyPreset ?? null) !==
          (change.after?.autonomyPreset ?? null)
      )
        conflict("Change autonomy through agent.autonomy.");
      if (
        change.entity === "actor" &&
        ["actionPolicy", "capabilityProfile"].some(
          (field) =>
            JSON.stringify(change.before?.[field] ?? null) !==
            JSON.stringify(change.after?.[field] ?? null),
        ) &&
        (ctx.actor.kind !== "human" || person?.ownerId !== ctx.actor.id)
      )
        forbidden(
          "Only the agent owner can reverse an agent policy or profile change.",
        );
      if (
        ctx.actor.role !== "owner" &&
        person?.id !== ctx.actor.id &&
        person?.ownerId !== ctx.actor.id &&
        !(change.entity === "actor" && snapshot?.ownerId === ctx.actor.id)
      )
        forbidden("You cannot restore or remove this actor or token.");
    }
    if (event.op === "client.delete" || event.op === "history.revert") {
      const projects = event.changes.filter(
        ({ entity, before, after }) =>
          entity === "project" &&
          before &&
          after &&
          before.clientId !== after.clientId,
      );
      if (projects.length)
        await protectTime(
          ctx,
          await ctx.db.query.timeEntry.findMany({
            where: inArray(
              s.timeEntry.projectId,
              projects.map(({ id }) => id),
            ),
          }),
        );
    }
    const [previous] = await ctx.db
      .select({ id: s.event.id })
      .from(s.event)
      .where(eq(s.event.revertsId, id));
    if (previous) conflict("This event has already been reverted.");
    if (!event.changes.length)
      conflict("This event changed nothing, so there is nothing to undo.");
    // Undo moves a draft back under the same rule as assignment: only a
    // person takes it across the record line, and it takes that role's expiry.
    const drafts: string[] = [];
    for (const { entity, id, before } of event.changes) {
      if (entity !== "task" || before?.status !== "draft") continue;
      const [current] = await ctx.db
        .select()
        .from(s.task)
        .where(eq(s.task.id, id));
      if (!current) continue;
      const assignee =
        typeof before.assigneeId === "string"
          ? ((await ctx.db.query.actor.findFirst({
              columns: { id: true, kind: true, ownerId: true },
              where: eq(s.actor.id, before.assigneeId),
            })) ?? null)
          : null;
      await moveDraft(ctx, current, {
        status: "draft",
        sourceId: typeof before.sourceId === "string" ? before.sourceId : null,
        assignee,
      });
      drafts.push(id);
    }
    for (const change of [...event.changes].reverse())
      await ctx.audit.reverse(change, ctx.actor.kind);
    // A page's links come from its text and its accepted Verlauf entries.
    const linkedDocs = new Set<string>();
    const unarchivedDocs = new Set<string>();
    for (const { entity, id, before, after } of event.changes) {
      if (entity === "doc") {
        linkedDocs.add(id);
        if (!before?.archivedAt && after?.archivedAt) unarchivedDocs.add(id);
      }
      const entryDoc = (before ?? after)?.docId;
      if (entity === "doc_entry" && typeof entryDoc === "string")
        linkedDocs.add(entryDoc);
    }
    for (const docId of linkedDocs) await syncDocLinks(ctx, docId);
    if (unarchivedDocs.size) {
      // If reverting a merge restored an archived page, point [[slug]] links
      // that were repointed during the merge back to the restored page.
      const restored = await ctx.db
        .select({ id: s.doc.id, slug: s.doc.slug, aliases: s.doc.aliases })
        .from(s.doc)
        .where(
          and(inArray(s.doc.id, [...unarchivedDocs]), isNull(s.doc.archivedAt)),
        );
      for (const page of restored) {
        const targets = [page.slug, ...page.aliases];
        await ctx.db
          .update(s.docLink)
          .set({ targetDocId: page.id })
          .where(
            and(
              eq(s.docLink.targetKind, "doc"),
              inArray(s.docLink.rawTarget, targets),
            ),
          );
      }
    }
    for (const { entity, id, before, after } of event.changes) {
      if (!before) continue;
      if (
        entity === "task" &&
        typeof before.assigneeId === "string" &&
        before.status !== "done" &&
        before.status !== "trash"
      ) {
        const former = await ctx.db.query.actor.findFirst({
          where: and(
            eq(s.actor.id, before.assigneeId),
            isNotNull(s.actor.removedAt),
          ),
        });
        if (former) {
          const task = await ctx.db.query.task.findFirst({
            where: eq(s.task.id, id),
          });
          if (task?.assigneeId === former.id)
            await ctx.audit.update("task", task, { assigneeId: null });
        }
      }
      if (
        entity === "routine" &&
        !before.removedAt &&
        typeof before.assigneeId === "string"
      ) {
        const former = await ctx.db.query.actor.findFirst({
          where: and(
            eq(s.actor.id, before.assigneeId),
            isNotNull(s.actor.removedAt),
          ),
        });
        if (former)
          conflict(
            "Restore the former member's access before undoing removal of their routine.",
          );
      }
      try {
        if (
          entity === "doc" &&
          (before.parentId !== after?.parentId ||
            before.projectId !== after?.projectId)
        ) {
          const [doc] = await ctx.db
            .select()
            .from(s.doc)
            .where(eq(s.doc.id, id));
          await validateDocPlacement(
            ctx.db,
            doc,
            Boolean(after && before.projectId !== after.projectId),
          );
        }
        if (
          entity === "project" &&
          before.parentId &&
          before.parentId !== after?.parentId
        ) {
          const [parent] = await ctx.db
            .select()
            .from(s.project)
            .where(eq(s.project.id, String(before.parentId)));
          await validateProjectParent(ctx.db, parent, id);
        }
        if (
          entity === "project" &&
          typeof before.slug === "string" &&
          typeof after?.slug === "string" &&
          before.slug !== after.slug
        ) {
          await renamePortfolioProject(ctx, after.slug, before.slug);
        }
        if (entity === "portfolio_link") {
          await validateRef(ctx, String(before.from), true);
          await validateRef(ctx, String(before.to), true);
        }
        if (entity === "win" && before.of && !before.removedAt)
          await validateRef(ctx, String(before.of), true);
      } catch (error) {
        if (
          error instanceof OpError &&
          (error.code === "validation" || error.code === "not_found")
        )
          conflict(error.message);
        throw error;
      }
    }
    for (const draft of drafts) await settleDraft(ctx, draft);
    const result = await ctx.audit.flush(`Reverted ${event.op}.`, id, {
      entity: event.entity,
      id: event.entityId,
    });
    if (!result) throw new Error("Missing revert audit record.");
    return { id: result.id, revertsId: id };
  },
});

const sweep = defineOp({
  name: "sweep",
  mcp: "code-only",
  summary: "Move stale tasks and issue expiry notices.",
  kind: "write",
  input: z.strictObject({}),
  async handler(ctx) {
    const result = { backlogged: 0, scheduled: 0, notified: 0, trashed: 0 };
    const areas = await readAreas(ctx.db);
    if (areas.runner) await expireRuns(ctx);
    const dueSoon = daysAfter(new Date(today(ctx)), 2)
      .toISOString()
      .slice(0, 10);
    const stale = await ctx.db
      .select()
      .from(s.task)
      .where(
        and(
          eq(s.task.status, "todo"),
          isNotNull(s.task.assigneeId),
          lt(s.task.plannedOn, today(ctx, true)),
          or(isNull(s.task.dueOn), gt(s.task.dueOn, dueSoon)),
        ),
      );
    for (const task of stale) {
      await transition(ctx, task, "backlog", { action: "sweep" });
      await ctx.audit.flush(`Moved stale Z-${task.num} to backlog.`);
      result.backlogged++;
    }
    const due = await ctx.db
      .select()
      .from(s.task)
      .where(and(eq(s.task.status, "backlog"), lte(s.task.dueOn, dueSoon)));
    for (const task of due) {
      await transition(ctx, task, "todo", { action: "sweep" });
      await ctx.audit.flush(`Scheduled Z-${task.num}.`);
      result.scheduled++;
    }
    const expired = await ctx.db
      .select()
      .from(s.task)
      .where(
        and(
          eq(s.task.status, "backlog"),
          isNull(s.task.dueOn),
          lt(s.task.expiresAt, stamp(ctx)),
        ),
      );
    for (const task of expired) {
      const [item] = await ctx.db
        .select()
        .from(s.inboxItem)
        .where(
          and(
            eq(s.inboxItem.taskId, task.id),
            eq(s.inboxItem.kind, "expiry"),
            isNull(s.inboxItem.clearedAt),
          ),
        )
        .orderBy(desc(s.inboxItem.createdAt))
        .limit(1);
      if (!item) {
        await notify(ctx, task, "expiry", task.assigneeId ?? task.creatorId);
        await ctx.audit.flush(`Notified about expired Z-${task.num}.`);
        result.notified++;
      } else if (new Date(item.createdAt) <= daysAfter(ctx.now, -7)) {
        await transition(ctx, task, "trash", { action: "sweep" });
        await ctx.audit.flush(`Trashed expired Z-${task.num}.`);
        result.trashed++;
      }
    }
    // A record ends at its own deadline (recordDays, set when it became
    // one); a blocker waits 14 days for its person.
    const record = recordSql(s.task, recordCreator, recordAssignee);
    const drafts = await ctx.db
      .select({ task: s.task })
      .from(s.task)
      .innerJoin(recordCreator, eq(recordCreator.id, s.task.creatorId))
      .leftJoin(recordAssignee, eq(recordAssignee.id, s.task.assigneeId))
      .where(
        and(
          eq(s.task.status, "draft"),
          sql`case when ${record} then coalesce(${s.task.expiresAt} < ${stamp(ctx)}, ${s.task.createdAt} < ${daysAfter(ctx.now, -recordDays).toISOString()})
            else ${s.task.createdAt} < ${daysAfter(ctx.now, -14).toISOString()} end`,
        ),
      )
      .then((rows) => rows.map((row) => row.task));
    for (const task of drafts) {
      await transition(ctx, task, "trash", { action: "sweep" });
      await ctx.audit.flush(`Trashed stale draft Z-${task.num}.`);
      result.trashed++;
    }
    if (areas.ideas) {
      const ideaSweep = await sweepIdeas(ctx);
      result.notified +=
        ideaSweep.experimentDueNotified + ideaSweep.ideaRevisitNotified;
    }
    await sweepRoutines(ctx);
    await sweepRequests(ctx);
    await expireCredentials(ctx);
    if (areas.keys) await expireKeyLeases(ctx);
    if (areas.wiki) await runMemoryUpkeep(ctx, { scheduled: true });
    if (areas.time) {
      const timeGuardrails = await sweepTimeGuardrails(ctx);
      const budgetAlerts = await checkProjectBudgets(ctx, undefined, true);
      result.notified +=
        timeGuardrails.remindersSent +
        timeGuardrails.runawayAlertsSent +
        budgetAlerts.alertsSent;
    }
    return result;
  },
});
export const systemOps = (getManifest: () => readonly ManifestEntry[]) =>
  [prime(getManifest), search, historyList, revert, sweep] as const;
