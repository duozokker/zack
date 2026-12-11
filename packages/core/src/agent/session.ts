import type Anthropic from "@anthropic-ai/sdk";
import { t } from "@zack/i18n";
import { and, eq, sql } from "drizzle-orm";
import { type Area, namespaceArea } from "../area-definitions.ts";
import { AreaDisabledError, areaDisabled, isAreaOn } from "../areas.ts";
import { type Db, deferredTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import type { EventBus } from "../events.ts";
import { languageOfActor } from "../language.ts";
import type { Actor } from "../ops/define.ts";
import { invokeOpWithEvents, normalizeOpError } from "../ops/index.ts";

export type Session = typeof s.agentSession.$inferSelect;
export type AgentActionRow = typeof s.agentAction.$inferSelect;
type Message = Anthropic.MessageParam;

export async function openSession(
  db: Db,
  key: string,
  meta: Record<string, unknown> = {},
) {
  await db
    .insert(s.agentSession)
    .values({ key, meta })
    .onConflictDoNothing({ target: s.agentSession.key });
  const [session] = await db
    .select()
    .from(s.agentSession)
    .where(eq(s.agentSession.key, key));
  return session;
}

export async function findSession(db: Db, key: string) {
  const [session] = await db
    .select()
    .from(s.agentSession)
    .where(eq(s.agentSession.key, key));
  return session;
}

export async function loadSession(db: Db, id: string) {
  const [session] = await db
    .select()
    .from(s.agentSession)
    .where(eq(s.agentSession.id, id));
  return session;
}

/** Tool uses without results break the conversation; close them before continuing. */
export function repairMessages(messages: Message[]) {
  const last = messages.at(-1);
  if (last?.role !== "assistant" || !Array.isArray(last.content)) return;
  const open = last.content.filter((block) => block.type === "tool_use");
  if (open.length)
    messages.push({
      role: "user",
      content: open.map((block) => ({
        type: "tool_result" as const,
        tool_use_id: block.id,
        content: "Abgebrochen.",
        is_error: true,
      })),
    });
}

/**
 * Appends the requester's message once per turn id, so a retried job resumes
 * the same turn instead of asking twice. Read, change and the new lease happen
 * under the session row lock: a later attempt always sees what an earlier one
 * journalled, and an older run still going can save nothing over it.
 */
export async function startTurn(
  db: Db,
  sessionId: string,
  turnId: string,
  requesterId: string,
  content: string,
) {
  return db.transaction(async (tx) => {
    const [session] = await tx
      .select()
      .from(s.agentSession)
      .where(eq(s.agentSession.id, sessionId))
      .for("update");
    if (session.journal.turns[turnId]) return session;
    const messages = session.messages as Message[];
    repairMessages(messages);
    if (messages.at(-1)?.role === "user")
      messages.push({ role: "assistant", content: "(keine Antwort)" });
    messages.push({ role: "user", content: [{ type: "text", text: content }] });
    const journal = {
      ...session.journal,
      turns: {
        ...session.journal.turns,
        [turnId]: { start: messages.length - 1, requesterId },
      },
    };
    const [saved] = await tx
      .update(s.agentSession)
      .set({
        messages,
        journal,
        lease: sql`${s.agentSession.lease} + 1`,
        updatedAt: new Date().toISOString(),
      })
      .where(eq(s.agentSession.id, sessionId))
      .returning();
    return saved;
  });
}

/** A newer run of the turn took the session over; this run may change nothing. */
export class Superseded extends Error {
  constructor() {
    super("Superseded by a newer run of this session.");
  }
}

/**
 * Takes the session for one run: the next fencing token. Every save and write
 * of an older run is refused from now on.
 */
export async function claimLease(db: Db, id: string) {
  const [session] = await db
    .update(s.agentSession)
    .set({ lease: sql`${s.agentSession.lease} + 1` })
    .where(eq(s.agentSession.id, id))
    .returning();
  return session;
}

export async function saveSession(
  db: Db,
  session: Pick<Session, "id" | "messages" | "journal">,
  lease?: number,
) {
  const saved = await db
    .update(s.agentSession)
    .set({
      messages: session.messages,
      journal: session.journal,
      updatedAt: new Date().toISOString(),
    })
    .where(
      and(
        eq(s.agentSession.id, session.id),
        lease === undefined ? undefined : eq(s.agentSession.lease, lease),
      ),
    )
    .returning({ id: s.agentSession.id });
  if (lease !== undefined && !saved.length) throw new Superseded();
}

export async function resetSession(db: Db, id: string) {
  await db
    .update(s.agentSession)
    .set({
      messages: [],
      journal: { turns: {}, calls: {} },
      updatedAt: new Date().toISOString(),
    })
    .where(eq(s.agentSession.id, id));
}

/**
 * Stops one turn: the newest turn this person started before `before` (a Slack
 * ts in seconds). A finished turn, or someone else's, is left alone.
 */
export async function requestStop(
  db: Db,
  key: string,
  by: { actorId: string; before: number },
) {
  const session = await findSession(db, key);
  if (!session) return undefined;
  // Turn ids end in the Slack ts of the person's message.
  const [turnId, turn] =
    Object.entries(session.journal.turns)
      .filter(([id]) => !(Number(id.split(":").at(-1)) > by.before))
      .sort(([, a], [, b]) => b.start - a.start)
      .at(0) ?? [];
  if (!turnId || !turn || turn.done || turn.requesterId !== by.actorId)
    return undefined;
  // The cancellation is stored on the turn's own key in the same statement:
  // a later turn clears the live flag, never this record.
  await db
    .update(s.agentSession)
    .set({
      stopRequestedAt: new Date().toISOString(),
      meta: sql`coalesce(${s.agentSession.meta}, '{}'::jsonb) || jsonb_build_object('stopTurn', ${turnId}::text, 'stopped', coalesce(${s.agentSession.meta}->'stopped', '{}'::jsonb) || jsonb_build_object(${turnId}::text, true))`,
    })
    .where(eq(s.agentSession.id, session.id));
  return turnId;
}

/** Whether Stop was pressed on this turn, from the session row. */
export function turnStopped(
  row: {
    stopRequestedAt?: string | null;
    meta: Record<string, unknown> | null;
    journal?: { turns: Record<string, { stopped?: boolean }> };
  },
  turnId: string,
) {
  const stopped = row.meta?.stopped as Record<string, unknown> | undefined;
  return (
    !!stopped?.[turnId] ||
    (!!row.stopRequestedAt && row.meta?.stopTurn === turnId) ||
    !!row.journal?.turns[turnId]?.stopped
  );
}

export async function createAction(
  db: Db,
  values: typeof s.agentAction.$inferInsert,
) {
  const [row] = await db.insert(s.agentAction).values(values).returning();
  return row;
}

export type ActionOutcome =
  | { status: "done" | "declined"; action: AgentActionRow; message: string }
  | { status: "failed"; action: AgentActionRow; message: string }
  | {
      status: "forbidden";
      action: AgentActionRow;
      message: string;
      area?: Area;
    }
  | { status: "already"; action: AgentActionRow; message: string }
  | { status: "missing"; message: string };

/**
 * A click on an action button is a direct human action: it runs as the person
 * who clicked, with their own permissions, exactly once. Claim, operation and
 * outcome commit together, so a crash leaves the action pending, never half
 * done; a failed operation rolls back alone and is recorded as failed.
 * `meta.runAs`: inferred work the requester approved runs as their agent actor.
 */
export async function decideAction(
  runtime: { db: Db; bus?: EventBus },
  id: string,
  decider: Actor,
  approve: boolean,
  via: (typeof s.via.enumValues)[number],
  selections?: string[],
): Promise<ActionOutcome> {
  const { db } = runtime;
  const [current] = await db
    .select()
    .from(s.agentAction)
    .where(eq(s.agentAction.id, id));
  if (!current) return { status: "missing", message: "Unbekannte Aktion." };
  // What the click answers is read by the person who clicked.
  const language = await languageOfActor(db, decider);
  if (current.actorId && current.actorId !== decider.id)
    return {
      status: "forbidden",
      action: current,
      message: t(language, "serverSlack.decideOwnOnly"),
    };
  if (selections || current.meta?.options) {
    const choices = current.meta?.options;
    if (
      !approve ||
      current.kind !== "inbox" ||
      !["task.answer", "request.answer"].includes(current.op ?? "") ||
      current.meta?.runAs ||
      !Array.isArray(choices) ||
      !selections?.length ||
      new Set(selections).size !== selections.length ||
      selections.some((choice) => !choices.includes(choice))
    ) {
      return {
        status: "forbidden",
        action: current,
        message: t(language, "serverSlack.chooseShown"),
      };
    }
  }
  return deferredTransaction(db, async (tx, deferred) => {
    const op = approve ? current.op : current.declineOp;
    const areas = [
      via === "slack" ? ("slack" as const) : undefined,
      namespaceArea(current.op),
      !approve && current.declineOp
        ? namespaceArea(current.declineOp)
        : undefined,
    ];
    for (const area of new Set(areas))
      if (area && area !== "core" && !(await isAreaOn(tx, area)))
        return {
          status: "forbidden",
          action: current,
          area,
          message: areaDisabled(area).message,
        };
    const [claimed] = await tx
      .update(s.agentAction)
      .set({
        status: "running",
        decidedBy: decider.id,
        decidedAt: new Date().toISOString(),
      })
      // Only a pending action can be claimed; concurrent clicks lose here.
      .where(and(eq(s.agentAction.id, id), eq(s.agentAction.status, "pending")))
      .returning();
    if (!claimed) {
      const [latest] = await tx
        .select()
        .from(s.agentAction)
        .where(eq(s.agentAction.id, id));
      return {
        status: "already" as const,
        action: latest ?? current,
        message:
          latest?.status === "declined"
            ? "Bereits abgelehnt."
            : latest?.status === "failed"
              ? `Fehlgeschlagen: ${latest.result ?? ""}`.trim()
              : "Bereits erledigt.",
      };
    }
    const input = approve ? claimed.input : claimed.declineInput;
    // Slack's legacy task question offers a one-time choice. A stale copy of
    // the card may still generate a click after a reply settled the task.
    if (
      via === "slack" &&
      op === "task.answer" &&
      claimed.meta?.inboxItem &&
      typeof input?.id === "number"
    ) {
      const task = await tx.query.task.findFirst({
        where: eq(s.task.num, input.id),
        columns: { answer: true, answerBy: true },
      });
      if (task?.answer) {
        const [action] = await tx
          .update(s.agentAction)
          .set({
            status: "done",
            label: task.answer,
            decidedBy: task.answerBy,
          })
          .where(eq(s.agentAction.id, id))
          .returning();
        return { status: "already" as const, action, message: "" };
      }
    }
    let status: "done" | "declined" | "failed" = approve ? "done" : "declined";
    let message = approve ? "Erledigt." : "Abgelehnt.";
    // A button decides on the task as it was shown: a draft button never
    // finishes reviewed work, a proposal never runs on a task that moved on.
    const expect = claimed.meta?.expect as
      | { num?: unknown; status?: unknown }
      | undefined;
    if (op && typeof expect?.num === "number") {
      const [task] = await tx
        .select({ status: s.task.status })
        .from(s.task)
        .where(eq(s.task.num, expect.num))
        .for("update");
      if (task?.status !== expect.status) {
        const [action] = await tx
          .update(s.agentAction)
          .set({
            status: "failed",
            result: `Z-${expect.num} hat sich inzwischen geändert. Bitte in Zack ansehen.`,
          })
          .where(eq(s.agentAction.id, id))
          .returning();
        return {
          status: "failed" as const,
          action,
          message: action.result ?? "",
        };
      }
    }
    if (op) {
      try {
        const runAs = claimed.meta?.runAs;
        let actor = decider;
        if (approve && typeof runAs === "string") {
          const [delegate] = await tx
            .select()
            .from(s.actor)
            .where(and(eq(s.actor.id, runAs), eq(s.actor.ownerId, decider.id)));
          if (!delegate) throw new Error("Zack-Agent nicht gefunden.");
          actor = delegate;
        }
        await invokeOpWithEvents(
          {
            db: tx,
            bus: runtime.bus,
            actor,
            via,
            now: new Date(),
            deferred,
            // Only a command verified against the person's own message is theirs.
            proposed: claimed.meta?.verified !== true,
          },
          op,
          selections ? { ...input, selections } : (input ?? {}),
        );
      } catch (error) {
        const failure = normalizeOpError(error);
        if (failure.code === "area_disabled") {
          await tx
            .update(s.agentAction)
            .set({ status: "pending", decidedBy: null, decidedAt: null })
            .where(eq(s.agentAction.id, id));
          return {
            status: "forbidden",
            action: current,
            area:
              failure instanceof AreaDisabledError ? failure.area : undefined,
            message: failure.message,
          };
        }
        status = "failed";
        message = failure.message;
      }
    }
    const [action] = await tx
      .update(s.agentAction)
      .set({ status, result: message })
      .where(eq(s.agentAction.id, id))
      .returning();
    return { status, action, message };
  });
}
