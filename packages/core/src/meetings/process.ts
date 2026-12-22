import { formatDate, type Language, t } from "@zack/i18n";
import {
  and,
  desc,
  eq,
  inArray,
  isNull,
  ne,
  sql,
} from "drizzle-orm";
import { queueSignal } from "../agent-signals.ts";
import {
  extractBatches,
  hasEvidence,
  normalizeEvidence,
} from "../ai/batches.ts";
import type { ExtractionResult } from "../ai/index.ts";
import { detectAiProblem, persistentProblem } from "../ai/problem.ts";
import { AiUnavailable } from "../ai/run.ts";
import { type Db, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, OpError } from "../errors.ts";
import { Audit } from "../events.ts";
import { unreadMeeting, type unreadMeetingActions } from "../inbox-cards.ts";
import { formatMeetingAddendum } from "../inbox-copy.ts";
import { languageOfActor, resolvedWorkspaceLanguage } from "../language.ts";
import type { OpContext, RunContext } from "../ops/define.ts";
import { checkText, daysAfter, today } from "../ops/fields.ts";
import { workingAgent } from "../ops/person-agent.ts";
import { activeRecipient } from "../ops/recipients.ts";
import { catalog, startJobs } from "../ops/sources.ts";
import { createTask } from "../ops/tasks.ts";
import { configuredPush, sendPush } from "../push.ts";
import { meetingModel } from "./model.ts";
import {
  inMeetingHistory,
  meetingEvents,
  meetingVisible,
} from "./visibility.ts";

type Source = typeof s.source.$inferSelect;
type Meeting = typeof s.meeting.$inferSelect;
const openStates = ["draft", "backlog", "todo", "doing", "review"] as const;
const maxTasks = 10;

const tz = () => process.env.ZACK_TZ ?? "Europe/Berlin";
export const shortDate = (at: string, language: Language) =>
  formatDate(language, at, {
    day: "numeric",
    month: "numeric",
    timeZone: tz(),
  });

/** The open tasks the previous meeting of the same series produced. */
export async function previousMeeting(
  db: Db,
  meeting: Meeting,
  viewer: string,
) {
  if (!meeting.seriesId) return undefined;
  const [previous] = await db
    .select()
    .from(s.meeting)
    .where(
      and(
        eq(s.meeting.seriesId, meeting.seriesId),
        ne(s.meeting.id, meeting.id),
        sql`${s.meeting.startedAt} < ${meeting.startedAt}`,
        eq(s.meeting.state, "ready"),
        meetingVisible(viewer),
      ),
    )
    .orderBy(sql`${s.meeting.startedAt} desc`)
    .limit(1);
  return previous;
}
/** The tasks a meeting produced: those its accepted proposals became. */
export async function meetingTasks(db: Db, meeting: Pick<Meeting, "id">) {
  const assignee = sql<
    string | null
  >`(select ${s.actor.handle} from ${s.actor} where ${s.actor.id} = ${s.task.assigneeId})`;
  return db
    .select({
      id: s.task.id,
      num: s.task.num,
      title: s.task.title,
      status: s.task.status,
      assigneeId: s.task.assigneeId,
      assignee,
      dueOn: s.task.dueOn,
      project: sql<
        string | null
      >`(select ${s.project.slug} from ${s.project} where ${s.project.id} = ${s.task.projectId})`,
    })
    .from(s.task)
    .where(
      and(
        sql`${s.task.id} in (select ${s.meetingProposal.taskId} from ${s.meetingProposal} where ${s.meetingProposal.meetingId} = ${meeting.id} and ${s.meetingProposal.kind} = 'task')`,
        ne(s.task.status, "trash"),
      ),
    )
    .orderBy(s.task.num);
}

/** The meeting that owns a source: only its stored sourceId links them. */
export async function loadMeeting(db: Db, source: Pick<Source, "id">) {
  const [meeting] = await db
    .select()
    .from(s.meeting)
    .where(eq(s.meeting.sourceId, source.id));
  return meeting;
}

/**
 * Extraction for a meeting source, run by the source worker. Without a model
 * key or budget the meeting is still filed and a connected agent gets a task
 * to process it through meeting.submit.
 */
export async function extractMeeting(
  ctx: OpContext,
  source: Source,
  attempt?: string,
) {
  const meeting = await loadMeeting(ctx.db, source);
  const model = meeting
    ? meetingModel(ctx.db, ctx.extractor)
    : { reason: "Meeting nicht gefunden." };
  let reason = "reason" in model ? model.reason : undefined;
  let result: ExtractionResult | undefined;
  if (meeting && "extractor" in model) {
    try {
      const { projects, ...work } = await catalog(ctx.db, ctx.now);
      const previous = await previousMeeting(ctx.db, meeting, meeting.ownerId);
      const handles = new Map(
        (
          await ctx.db
            .select({ id: s.actor.id, handle: s.actor.handle })
            .from(s.actor)
        ).map((actor) => [actor.id, actor.handle]),
      );
      result = await extractBatches(model.extractor, {
        source,
        ...work,
        projects: projects.map(({ id: _id, ...project }) => project),
        project: projects.find((project) => project.id === meeting.projectId)
          ?.slug,
        uploader: "zack-ki",
        recipientLanguage: await resolvedWorkspaceLanguage(ctx.db),
        meetingDate: meeting.startedAt,
        meeting: {
          participants: meeting.participants.map((person) => ({
            name: person.name,
            ...(person.actorId ? { handle: handles.get(person.actorId) } : {}),
            ...(person.external ? { external: true } : {}),
          })),
          previousOpen: previous
            ? (await meetingTasks(ctx.db, previous))
                .filter((task) => task.status !== "done")
                .map(({ num, title, assignee }) => ({ num, title, assignee }))
            : [],
        },
      });
    } catch (error) {
      reason =
        error instanceof OpError || error instanceof AiUnavailable
          ? error.message
          : "Die KI-Auswertung ist fehlgeschlagen.";
    }
  }
  await finishMeeting(ctx, source.id, attempt, result, reason);
}

/** Writes an extraction result for a meeting, from the model or an agent. */
export async function finishMeeting(
  ctx: OpContext,
  sourceId: string,
  attempt: string | undefined,
  result: ExtractionResult | undefined,
  reason?: string,
) {
  const afterCommit: RunContext["afterCommit"] = [];
  let run: RunContext | undefined;
  const outcome = await writeTransaction(ctx.db, async (db) => {
    const [source] = await db
      .select()
      .from(s.source)
      .where(eq(s.source.id, sourceId))
      .for("update");
    if (
      !source ||
      (attempt !== undefined &&
        (source.status !== "processing" ||
          source.meta?.processingAttempt !== attempt))
    )
      return undefined;
    const meeting = await loadMeeting(db, source);
    const now = ctx.clock?.() ?? new Date();
    const audit = new Audit(db, {
      actorId: ctx.actor.id,
      via: ctx.via,
      op: "meeting.process",
      at: now.toISOString(),
    });
    run = { ...ctx, db, now, audit, afterCommit };
    // A source without its meeting is nobody's to read about.
    audit.restrictTo(meeting ? meetingEvents(meeting) : []);
    const wsLanguage = await resolvedWorkspaceLanguage(db);
    if (!meeting || meeting.meta.deletedAt) {
      await audit.update("source", source, { status: "ready" });
      await audit.flush(
        t(wsLanguage, "serverErrors.auditMeetingCompletedNoRow"),
      );
      return audit.events;
    }
    const meta = { ...source.meta };
    delete meta.processingStartedAt;
    // A document arrived while this attempt ran (the meeting went back to
    // waiting): keep what this attempt found, then read the newer text.
    const newer = meeting.state === "waiting";
    if (newer) {
      if (result)
        await applyResult(run, meeting, source, result, { waiting: true });
      await audit.update("source", source, { status: "held", meta });
      await audit.flush(t(wsLanguage, "serverErrors.auditMeetingWaitingNewer"));
      return audit.events;
    }
    if (!result) {
      await handToAgent(run, meeting, reason ?? "KI nicht verfügbar.");
      await audit.update("source", source, {
        status: "failed",
        error: reason ?? null,
        meta,
      });
      await audit.flush(t(wsLanguage, "serverErrors.auditMeetingHandedOff"));
      return audit.events;
    }
    await applyResult(run, meeting, source, result);
    await audit.update("source", source, {
      status: "ready",
      error: null,
      meta,
    });
    await audit.flush(t(wsLanguage, "serverErrors.auditMeetingProcessed"));
    return audit.events;
  });
  if (outcome) ctx.bus?.publish(outcome);
  if (run) startJobs(afterCommit, { ...run, db: ctx.db });
  return outcome !== undefined;
}

/**
 * No model read it: the meeting waits on its owner's page ("wartet auf
 * Auswertung") and their agent reads it and answers with meeting.submit. The
 * agent finds it in its manual (`leftUndone`) and hears of it now; the
 * signal names only the ID. An owner without an agent gets the meeting's one
 * card with what helps: trying again, or connecting an agent. No task: a
 * task is for the whole team, the meeting is not.
 */
async function handToAgent(ctx: RunContext, meeting: Meeting, reason: string) {
  await ctx.audit.update("meeting", meeting, {
    state: "agent",
    meta: { ...meeting.meta, agentReason: reason },
  });
  // A departed owner's meeting waits, private, for deletion.
  if (!(await activeRecipient(ctx.db, meeting.ownerId))) return;
  const agent = await workingAgent(ctx.db, meeting.ownerId, ctx.now);
  if (agent) {
    await queueSignal(ctx.db, {
      agentId: agent.id,
      kind: "assignment",
      message: `A meeting waits for you to read it · read meeting.get ${meeting.id} with text, answer with meeting.submit`,
      at: ctx.now.toISOString(),
    });
    return;
  }
  const action: (typeof unreadMeetingActions)[number] = persistentProblem(
    detectAiProblem(reason),
  )
    ? "connect-agent"
    : "retry";
  const [card] = await openCards(ctx, meeting);
  if (card) await ctx.audit.update("inbox_item", card, { action });
  else
    await ctx.audit.insert("inbox_item", {
      actorId: meeting.ownerId,
      kind: "meeting",
      meetingId: meeting.id,
      title: meeting.title,
      action,
    });
}

/** The meeting's card (one, however it came), while its owner has it open. */
function openCards(ctx: RunContext, meeting: Meeting) {
  return ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        eq(s.inboxItem.meetingId, meeting.id),
        eq(s.inboxItem.kind, "meeting"),
        isNull(s.inboxItem.clearedAt),
      ),
    );
}

/**
 * Somebody reads the meeting now (another try, or an agent's answer): the
 * card no longer says that nobody could. One with proposals stays for them.
 */
export async function closeUnreadCard(ctx: RunContext, meeting: Meeting) {
  const [card] = await openCards(ctx, meeting);
  if (!card || !unreadMeeting({ meetingState: "agent", action: card.action }))
    return;
  const open = await hasOpenProposal(ctx, meeting);
  await ctx.audit.update(
    "inbox_item",
    card,
    open
      ? { action: null }
      : { clearedAt: ctx.now.toISOString(), action: "read" },
  );
}

/** A real calendar day (2099-02-30 is not), or null. */
export function realDate(value: string | null | undefined) {
  if (!value || !/^\d{4}-\d{2}-\d{2}$/u.test(value)) return null;
  const date = new Date(`${value}T12:00:00Z`);
  return !Number.isNaN(date.getTime()) &&
    date.toISOString().slice(0, 10) === value
    ? value
    : null;
}

/**
 * Turns an extraction into proposals. Nothing here becomes real: a task, a
 * comment on an existing task or a decision in the Verlauf exists only after
 * a person accepts it (meeting.accept). Every proposal keeps a stable key (its
 * quote, or the task it updates), so a re-run never brings back what was
 * accepted or discarded, and a reworded title is the same proposal.
 */
export async function applyResult(
  ctx: RunContext,
  meeting: Meeting,
  source: Source,
  result: ExtractionResult,
  options: { waiting?: boolean } = {},
) {
  ctx.audit.restrictTo(meetingEvents(meeting));
  const db = ctx.db;
  // Notes written into a shared proposal follow the workspace language.
  const language = await resolvedWorkspaceLanguage(db);
  const { projects } = await catalog(db, ctx.now);
  const bySlug = new Map(projects.map((project) => [project.slug, project]));
  const actorRows = await db
    .select()
    .from(s.actor)
    .where(isNull(s.actor.disabledAt));
  const byHandle = new Map(actorRows.map((actor) => [actor.handle, actor]));
  const normalizedSource = normalizeEvidence(source.text);
  const validText = (check: () => void) => {
    try {
      check();
      return true;
    } catch {
      return false;
    }
  };

  // Filing: a series that was filed before wins over the model's guess.
  let series: typeof s.meetingSeries.$inferSelect | undefined;
  if (meeting.seriesId)
    [series] = await db
      .select()
      .from(s.meetingSeries)
      .where(eq(s.meetingSeries.id, meeting.seriesId));
  const guessed = result.meeting?.project
    ? bySlug.get(result.meeting.project)
    : undefined;
  // A person's filing, also "no project", is never undone by a later read.
  const projectId = meeting.meta.filedBy
    ? meeting.projectId
    : series?.filedBy
      ? series.projectId
      : (series?.projectId ?? guessed?.id ?? meeting.projectId ?? null);
  if (series && !series.projectId && !series.filedBy && projectId) {
    const row = series;
    // A series is a private link: its writes are its owner's history.
    await inMeetingHistory(
      ctx.audit,
      [row.ownerId],
      "Meeting-Reihe einem Projekt zugeordnet.",
      (audit) => audit.update("meeting_series", row, { projectId }),
    );
  }
  const meetingProject = projects.find((project) => project.id === projectId);

  const known = await db
    .select()
    .from(s.meetingProposal)
    .where(eq(s.meetingProposal.meetingId, meeting.id));
  const keys = new Set(known.map((row) => `${row.kind}:${row.key}`));
  // The tasks this meeting already became are not talked about "again".
  const own = new Set(known.flatMap((row) => (row.taskId ? [row.taskId] : [])));
  const titles = new Set(known.map((row) => `${row.kind}:${row.titleKey}`));
  const seen = (kind: string, key: string, titleKey: string) =>
    keys.has(`${kind}:${key}`) || titles.has(`${kind}:${titleKey}`);
  const remember = (kind: string, key: string, titleKey: string) => {
    keys.add(`${kind}:${key}`);
    titles.add(`${kind}:${titleKey}`);
  };
  const open = await db
    .select()
    .from(s.task)
    .where(inArray(s.task.status, [...openStates]));
  const openByTitle = new Map(
    open.map((task) => [normalizeEvidence(task.title), task]),
  );
  const openByNum = new Map(open.map((task) => [task.num, task]));
  // Verified participants: only they are proposed as assignees.
  const people = new Set(
    meeting.participants.flatMap((person) =>
      person.actorId && !person.external ? [person.actorId] : [],
    ),
  );
  people.add(meeting.ownerId);
  const meetingDay = today({ ...ctx, now: new Date(meeting.startedAt) });
  const fresh: (typeof s.meetingProposal.$inferSelect)[] = [];
  let tasks = known.filter((row) => row.kind === "task").length;

  const drafts = [...result.tasks]
    .sort((a, b) => (b.confidence ?? 0) - (a.confidence ?? 0))
    .filter((draft) => hasEvidence(normalizedSource, draft.evidence))
    .filter((draft) =>
      validText(() => {
        checkText(ctx, "title", draft.title, true);
        checkText(ctx, "body", draft.body, true);
      }),
    );
  for (const draft of drafts) {
    const titleKey = normalizeEvidence(draft.title);
    const evidence = Array.from(draft.evidence).slice(0, 500).join("");
    const duplicateNum =
      typeof draft.duplicateOf === "number"
        ? draft.duplicateOf
        : Number.parseInt(
            String(draft.duplicateOf ?? "").replace(/^Z-/iu, ""),
            10,
          );
    const existing =
      openByTitle.get(titleKey) ??
      (Number.isInteger(duplicateNum)
        ? openByNum.get(duplicateNum)
        : undefined);
    if (existing) {
      // Already tracked: propose a note on that task instead of a twin.
      if (own.has(existing.id)) continue;
      if (seen("update", existing.id, existing.id)) continue;
      remember("update", existing.id, existing.id);
      fresh.push(
        await ctx.audit.insert("meeting_proposal", {
          meetingId: meeting.id,
          kind: "update",
          key: existing.id,
          titleKey: existing.id,
          payload: {
            title: existing.title,
            taskId: existing.id,
            taskNum: existing.num,
            evidence,
            // What the task's readers will see once the owner accepts it;
            // the owner can reword it first.
            note: t(language, "serverErrors.meetingDiscussedAgain", {
              date: shortDate(meeting.startedAt, language),
              quote: Array.from(evidence).slice(0, 180).join(""),
            }),
          },
        }),
      );
      continue;
    }
    const key = normalizeEvidence(draft.evidence);
    if (seen("task", key, titleKey)) continue;
    if (tasks >= maxTasks) continue;
    tasks++;
    remember("task", key, titleKey);
    // A project the model named for this task stays; otherwise the task
    // follows the meeting's filing until it is accepted.
    const inherit = draft.project == null;
    const project = inherit ? meetingProject : bySlug.get(draft.project ?? "");
    const named = draft.assigneeAmbiguous
      ? undefined
      : byHandle.get(draft.assignee ?? "");
    // Only someone verified to have taken part gets the work; a name the
    // transcript drops in is kept in the text, unassigned.
    const person = named && people.has(named.id) ? named : undefined;
    const weight = draft.weight ?? "hard";
    const assignee =
      person && !(weight === "hard" && person.kind === "agent")
        ? person
        : undefined;
    const body =
      named && !person
        ? `${draft.body ? `${draft.body}\n\n` : ""}${t(language, "serverErrors.meetingNamed", { handle: named.handle })}`
        : (draft.body ?? null);
    const dueOn = realDate(draft.dueOn);
    fresh.push(
      await ctx.audit.insert("meeting_proposal", {
        meetingId: meeting.id,
        kind: "task",
        key,
        titleKey,
        payload: {
          title: draft.title,
          body,
          assignee: assignee?.handle ?? null,
          project: project?.slug ?? null,
          ...(inherit ? { inherit: true } : {}),
          dueOn: dueOn && dueOn >= meetingDay ? dueOn : null,
          weight,
          priority: draft.priority ?? null,
          side: project?.tier === "produkt" ? (draft.side ?? null) : null,
          evidence,
        },
      }),
    );
  }
  for (const decision of result.meeting?.decisions ?? []) {
    if (!hasEvidence(normalizedSource, decision.evidence)) continue;
    const key = normalizeEvidence(decision.evidence);
    const titleKey = normalizeEvidence(decision.text);
    if (seen("decision", key, titleKey)) continue;
    remember("decision", key, titleKey);
    fresh.push(
      await ctx.audit.insert("meeting_proposal", {
        meetingId: meeting.id,
        kind: "decision",
        key,
        titleKey,
        payload: {
          title: decision.text,
          evidence: Array.from(decision.evidence).slice(0, 500).join(""),
        },
      }),
    );
  }

  const summary: s.MeetingSummary = {
    // Only accepted decisions; open questions are the model's reading.
    decisions: meeting.summary?.decisions ?? [],
    open: (result.meeting?.open ?? meeting.summary?.open ?? []).slice(0, 2),
  };
  const first = !meeting.meta.processedAt;
  const updated = await ctx.audit.update("meeting", meeting, {
    state: options.waiting ? "waiting" : "ready",
    summary,
    projectId,
    meta: {
      ...meeting.meta,
      ...(fresh.length || first ? { processedAt: ctx.now.toISOString() } : {}),
    },
  });
  if (source.projectId !== projectId)
    await db
      .update(s.source)
      .set({ projectId })
      .where(eq(s.source.id, source.id));
  if (fresh.length) await deliverCards(ctx, updated, fresh, !first);
}

/**
 * The owner's one card for the meeting, with its proposals inside. A
 * departed owner gets none: the meeting waits, private, for deletion.
 */
async function deliverCards(
  ctx: RunContext,
  meeting: Meeting,
  fresh: (typeof s.meetingProposal.$inferSelect)[],
  late: boolean,
) {
  const [owner] = await ctx.db
    .select({ id: s.actor.id })
    .from(s.actor)
    .where(and(eq(s.actor.id, meeting.ownerId), isNull(s.actor.disabledAt)));
  if (!owner) return;
  if ((await openCards(ctx, meeting)).length) return;
  const ownerLanguage = await languageOfActor(ctx.db, owner.id);
  await ctx.audit.insert("inbox_item", {
    actorId: owner.id,
    kind: "meeting",
    meetingId: meeting.id,
    title: late
      ? formatMeetingAddendum(meeting.title, ownerLanguage)
      : meeting.title,
    meta: late ? { late: true } : {},
  });
  const push = ctx.push ?? configuredPush;
  if (push)
    ctx.afterCommit.push((db) =>
      sendPush(db, push, owner.id, (language) => ({
        title: t(language, "serverPush.meetingTitle", {
          title: Array.from(meeting.title).slice(0, 60).join(""),
        }),
        body: t(language, "serverPush.meetingProposals", {
          count: fresh.length,
        }),
        path: `/meetings/${meeting.id}`,
        tag: `zack-meeting-${meeting.id}`,
      })),
    );
}

/** Only the owner decides, while their account is active. */
export function decides(
  meeting: Pick<Meeting, "ownerId">,
  actor: Pick<typeof s.actor.$inferSelect, "id" | "disabledAt">,
) {
  return actor.id === meeting.ownerId && !actor.disabledAt;
}

/** Accepting a decision publishes nothing: no project to file it, nobody else reads the meeting. */
export const decisionStays = (
  meeting: Pick<Meeting, "projectId" | "sharedAt">,
) => !meeting.projectId && !meeting.sharedAt;

/** A person's own wording for a proposal, replacing the generated text. */
export type Wording = { title?: string; body?: string | null };

/**
 * Accepts or discards proposals; accepted ones become real here and only
 * here. Accepting is publishing: what the owner accepted (their wording, or
 * the proposal as shown) is what the team sees, and nothing else of the
 * meeting: no link to it or its source, no quote. The task or note is one
 * event for the workspace; the proposal's state is another, for whoever may
 * see the meeting.
 */
export async function decideProposals(
  ctx: RunContext,
  meeting: Meeting,
  rows: (typeof s.meetingProposal.$inferSelect)[],
  accept: boolean,
  wording: Map<string, Wording> = new Map(),
) {
  const shared = ctx.audit.sibling();
  const team: RunContext = { ...ctx, audit: shared };
  const [filed] = meeting.projectId
    ? await ctx.db
        .select({ slug: s.project.slug })
        .from(s.project)
        .where(eq(s.project.id, meeting.projectId))
    : [];
  const done: {
    id: string;
    kind: string;
    task: number | null;
    /** A decision of a meeting without a project: no colleague finds it. */
    ownerOnly?: true;
  }[] = [];
  const decisions: (typeof s.meetingProposal.$inferSelect)[] = [];
  const touched = new Set<string>(
    Array.isArray(meeting.meta.touched)
      ? (meeting.meta.touched as string[])
      : [],
  );
  let workspaceLanguage: Language | undefined;
  for (const row of rows) {
    let taskId: string | null = null;
    let num: number | null = null;
    const own = wording.get(row.id);
    let payload = row.payload;
    if (accept && row.kind === "task") {
      const p = { ...row.payload, ...own };
      const dueOn = realDate(p.dueOn);
      const project = p.inherit ? filed?.slug : p.project;
      const task = await createTask(team, {
        title: p.title,
        body: p.body ?? undefined,
        project: project ?? undefined,
        assignee: p.assignee ?? null,
        side: p.side ?? null,
        weight: p.weight ?? "hard",
        priority: p.priority ?? undefined,
        dueOn,
        confirmed: true,
        status:
          dueOn &&
          dueOn >
            daysAfter(new Date(`${today(ctx)}T12:00:00Z`), 2)
              .toISOString()
              .slice(0, 10)
            ? "backlog"
            : "todo",
      });
      await shared.update("task", task, { fromMeeting: true });
      payload = { ...payload, ...own };
      taskId = task.id;
      num = task.num;
    }
    if (accept && row.kind === "update" && row.payload.taskId) {
      const [task] = await ctx.db
        .select()
        .from(s.task)
        .where(eq(s.task.id, row.payload.taskId))
        .for("update");
      // A note on a task that is gone or closed did nothing: say so, and
      // leave the proposal open to discard (or accept after reopening).
      if (!task || !openStates.some((state) => state === task.status))
        conflict(
          `Z-${row.payload.taskNum} ist inzwischen ${
            !task
              ? "gelöscht"
              : task.status === "trash"
                ? "im Papierkorb"
                : "erledigt"
          }: verwirf diesen Vorschlag oder öffne die Aufgabe wieder.`,
          "Discard this proposal (meeting.discard with its ID), or reopen the task and accept again.",
        );
      let body = own?.body ?? row.payload.note;
      if (body == null) {
        workspaceLanguage ??= await resolvedWorkspaceLanguage(ctx.db);
        body = t(workspaceLanguage, "meetingContent.discussedAgain");
      }
      const note = await shared.insert("comment", {
        taskId: task.id,
        authorId: ctx.actor.id,
        kind: "comment",
        body,
        fromMeeting: true,
      });
      touched.add(task.id);
      payload = { ...payload, note: body, commentId: note.id };
      taskId = task.id;
      num = task.num;
    }
    if (accept && row.kind === "decision") {
      payload = own?.title ? { ...payload, title: own.title } : payload;
      decisions.push({ ...row, payload });
    }
    await ctx.audit.update("meeting_proposal", row, {
      state: accept ? "accepted" : "discarded",
      payload,
      taskId,
      decidedBy: ctx.actor.id,
      decidedAt: ctx.now.toISOString(),
    });
    done.push({
      id: row.id,
      kind: row.kind,
      task: num,
      ...(accept && row.kind === "decision" && decisionStays(meeting)
        ? { ownerOnly: true as const }
        : {}),
    });
  }
  await fileDecisions(team, meeting, decisions);
  await shared.flush(
    accept ? "Aus einem Meeting übernommen." : "Meeting-Vorschläge verworfen.",
  );
  ctx.audit.adopt(shared);
  ctx.audit.restrictTo(meetingEvents(meeting));
  let current = meeting;
  if (decisions.length || touched.size)
    current = await ctx.audit.update("meeting", meeting, {
      summary: {
        decisions: [
          ...(meeting.summary?.decisions ?? []),
          ...decisions.map((row) => row.payload.title),
        ].slice(-5),
        open: meeting.summary?.open ?? [],
      },
      meta: { ...meeting.meta, touched: [...touched] },
    });
  await settleCards(ctx, current, accept);
  return done;
}

/**
 * Accepted decisions go on the project's timeline and, where the project has
 * a page, into its Verlauf (the wiki's memory, like doc.remember), one entry
 * each, as the owner accepted them: no quote, no title of the meeting and no
 * link back to it. A meeting without a project keeps them on the meeting,
 * where only its owner reads them (`ownerOnly` in the answer).
 */
async function fileDecisions(
  ctx: RunContext,
  meeting: Meeting,
  rows: (typeof s.meetingProposal.$inferSelect)[],
) {
  if (!rows.length || !meeting.projectId) return;
  for (const row of rows)
    await ctx.audit.insert("timeline", {
      projectId: meeting.projectId,
      at: meeting.startedAt,
      kind: "decision",
      title: row.payload.title,
      actorId: ctx.actor.id,
    });
  const [page] = await ctx.db
    .select({ id: s.doc.id })
    .from(s.doc)
    .where(
      and(
        eq(s.doc.projectId, meeting.projectId),
        isNull(s.doc.archivedAt),
        eq(s.doc.draft, false),
      ),
    )
    .orderBy(
      sql`case when ${s.doc.kind} = 'entity' then 0 else 1 end`,
      desc(s.doc.updatedAt),
    )
    .limit(1);
  if (!page) return;
  for (const row of rows)
    await ctx.audit.insert("doc_entry", {
      docId: page.id,
      at: meeting.startedAt,
      kind: "decision",
      text: row.payload.title,
      source: `meeting:${meeting.startedAt.slice(0, 10)}`,
      actorId: ctx.actor.id,
    });
}

const hasOpenProposal = async (ctx: RunContext, meeting: Meeting) =>
  !!(
    await ctx.db
      .select({ id: s.meetingProposal.id })
      .from(s.meetingProposal)
      .where(
        and(
          eq(s.meetingProposal.meetingId, meeting.id),
          eq(s.meetingProposal.state, "open"),
        ),
      )
      .limit(1)
  )[0];

/** Clears the owner's card once nothing is left to decide. */
export async function settleCards(
  ctx: RunContext,
  meeting: Meeting,
  accepted: boolean,
) {
  if (meeting.state === "asking") return;
  if (await hasOpenProposal(ctx, meeting)) return;
  // A later document of it may still wait for somebody to read it.
  for (const card of await openCards(ctx, meeting))
    if (!unreadMeeting({ ...card, meetingState: meeting.state }))
      await ctx.audit.update("inbox_item", card, {
        clearedAt: ctx.now.toISOString(),
        action: accepted ? "accepted" : "discarded",
      });
}
