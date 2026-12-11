import {
  eq,
  getTableColumns,
  type InferInsertModel,
  type InferSelectModel,
  is,
  SQL,
  sql,
} from "drizzle-orm";
import type { AnyPgColumn, AnyPgTable } from "drizzle-orm/pg-core";
import { addressAgentChanges } from "./agent-signals.ts";
import { readAreas } from "./areas.ts";
import type { LiveEvent } from "./contract.ts";
import type { Db } from "./db/index.ts";
import { requireRecordChange } from "./db/record-areas.ts";
import * as s from "./db/schema.ts";
import { conflict } from "./errors.ts";
import { releaseAtEnd } from "./ops/handoff-consent.ts";
import { redactKeyReview } from "./ops/key-review-privacy.ts";
import { publicHandoff } from "./ops/request-access.ts";
import { publicRun } from "./run-fields.ts";

/**
 * What leaves the server on `/api/v1/stream`. A request event says only
 * that requests changed: no id, run, task or actor, for anyone. Clients
 * refetch through request.list, which has the audience check.
 */
export function streamedEvent({
  audience: _audience,
  ...event
}: LiveEvent): LiveEvent {
  return event.entity === "request"
    ? { entity: "request", id: "", op: "request.changed", actorId: null }
    : event;
}

export class EventBus {
  private listeners = new Set<(event: LiveEvent) => void>();

  subscribe(listener: (event: LiveEvent) => void) {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  publish(events: LiveEvent[]) {
    for (const event of events) {
      for (const listener of this.listeners) {
        try {
          listener(event);
        } catch {
          this.listeners.delete(listener);
        }
      }
    }
  }
}

const tables = {
  actor: s.actor,
  workspace_area: s.workspaceArea,
  workspace_settings: s.workspaceSettings,
  removed_login: s.removedLogin,
  api_token: s.apiToken,
  project: s.project,
  task: s.task,
  comment: s.comment,
  inbox_item: s.inboxItem,
  task_link: s.taskLink,
  doc: s.doc,
  doc_version: s.docVersion,
  doc_pin: s.docPin,
  timeline: s.timelineEntry,
  source: s.source,
  file: s.file,
  push_subscription: s.pushSubscription,
  agent_run: s.agentRun,
  worker: s.worker,
  client: s.client,
  time_settings: s.timeSettings,
  time_entry: s.timeEntry,
  time_week: s.timeWeek,
  time_preference: s.timePreference,
  time_runaway_alert: s.timeRunawayAlert,
  time_favourite: s.timeFavourite,
  time_absence: s.timeAbsence,
  time_suggestion_dismissal: s.timeSuggestionDismissal,
  idea: s.idea,
  assumption: s.assumption,
  experiment: s.experiment,
  evidence: s.evidence,
  playbook: s.playbook,
  idea_vote: s.ideaVote,
  idea_rating: s.ideaRating,
  idea_round: s.ideaRound,
  idea_round_vote: s.ideaRoundVote,
  idea_comment: s.ideaComment,
  asset: s.asset,
  asset_metric: s.assetMetric,
  portfolio_link: s.portfolioLink,
  win: s.win,
  portfolio_suggestion: s.portfolioSuggestion,
  routine: s.routine,
  routine_run: s.routineRun,
  doc_entry: s.docEntry,
  doc_link: s.docLink,
  doc_suggestion: s.docSuggestion,
  memory_settings: s.memorySettings,
  memory_digest: s.memoryDigest,
  memory_import: s.memoryImport,
  memory_upkeep_run: s.memoryUpkeepRun,
  agent_connection: s.agentConnection,
  workspace_setting: s.workspaceSetting,
  ai_tier: s.aiTier,
  request: s.request,
  request_secret: s.requestSecret,
  meeting: s.meeting,
  meeting_connection: s.meetingConnection,
  meeting_series: s.meetingSeries,
  meeting_setting: s.meetingSetting,
  meeting_proposal: s.meetingProposal,
  key_access: s.keyAccess,
  key_version: s.keyVersion,
  key_group: s.keyGroup,
  key_bundle: s.keyBundle,
  key_lease: s.keyLease,
  ssh_registration: s.sshRegistration,
  invitation: s.invitation,
};
export type Entity = keyof typeof tables;
type Insert<E extends Entity> = InferInsertModel<(typeof tables)[E]>;
export type Row<E extends Entity> = InferSelectModel<(typeof tables)[E]>;
type Identifiable = AnyPgTable & { id: AnyPgColumn };

const revertibleFields = {
  task: new Set(["title", "body", "priority", "tags"]),
  // A Stand or agent note goes back with who wrote it, when and from what.
  doc: new Set([
    "title",
    "standMd",
    "standSources",
    "standUpdatedAt",
    "standUpdatedBy",
    "agentNotes",
    "agentNotesUpdatedAt",
    "agentNotesUpdatedBy",
    "bodyMd",
    "kind",
    "playbook",
  ]),
  idea: new Set([
    "title",
    "summary",
    "briefForWhom",
    "briefProblem",
    "briefToday",
    "briefSolution",
    "briefWhyNow",
    "notesMd",
    "tags",
  ]),
};
const bookkeepingFields = new Set(["updatedAt", "updatedBy", "lastActivityAt"]);

function snapshot(
  entity: Entity,
  row: s.Snapshot | null,
  runOutputReadable = true,
) {
  if (!row) return null;
  if (entity === "ssh_registration") {
    const { publicKey: _key, ...rest } = row;
    return rest;
  }
  if (entity === "agent_connection") {
    const { replacesConnection: _replacement, ...rest } = row;
    return rest;
  }
  if (entity === "api_token") {
    const { lastUsedAt: _lastUsedAt, ...rest } = row;
    return rest;
  }
  if (entity === "project") {
    // Activity time moves after each op and on every later write; reverts ignore it.
    const { lastActivityAt: _lastActivityAt, ...rest } = row;
    return rest;
  }
  if (entity === "push_subscription") return { id: row.id };
  if (entity === "agent_run") {
    // History keeps no pointer into requests or signals (internalRunFields).
    const { outputTail: _output, turnLeaseId: _lease, ...rest } = row;
    return publicRun(rest, runOutputReadable);
  }
  if (entity === "key_version") {
    const { ciphertext: _ciphertext, wrapped: _wrapped, ...metadata } = row;
    return metadata;
  }
  if (entity === "request_secret") {
    const { sealed: _sealed, ...rest } = row;
    return rest;
  }
  // A sealed credential never enters the history.
  if (entity === "meeting_connection") {
    const { secret, ...rest } = row;
    return { ...rest, secret: secret ? "[versiegelt]" : null };
  }
  // A restored invitation must not revive its link: send it again instead.
  if (entity === "invitation") {
    const { tokenHash: _tokenHash, ...rest } = row;
    return rest;
  }
  if (entity === "file") {
    const { data: _data, ...rest } = row;
    return rest;
  }
  return row;
}

const activityEntities = new Set<string>([
  "project",
  "task",
  "comment",
  "timeline",
  "time_entry",
  "source",
  "doc",
  "doc_entry",
  "doc_suggestion",
]);

/** A meeting's own records, and records that name one (its source, its card). */
export function meetingRecord(
  change: Pick<s.Change, "entity" | "before" | "after">,
) {
  if (meetingEntities.has(change.entity)) return true;
  const row = change.after ?? change.before;
  const meta = row?.meta as Record<string, unknown> | undefined;
  return (
    typeof row?.meetingId === "string" || typeof meta?.meetingId === "string"
  );
}
const meetingEntities = new Set<string>([
  "meeting",
  "meeting_proposal",
  "meeting_series",
]);
const same = (a: string[] | null, b: string[] | null) =>
  JSON.stringify(a) === JSON.stringify(b);

export class Audit {
  private changes: s.Change[] = [];
  /** Rows this operation touched that can belong to a project, for project activity. */
  readonly touched = {
    projects: new Set<string>(),
    tasks: new Set<string>(),
    docs: new Set<string>(),
    /** Projects this operation put to sleep, such as reverting a wake. */
    slept: new Set<string>(),
  };
  private areas?: ReturnType<typeof readAreas>;

  private guard(
    entity: Entity,
    before: s.Snapshot | null,
    after: s.Snapshot | null,
  ) {
    return requireRecordChange(
      this.db,
      () => (this.areas ??= readAreas(this.db)),
      entity,
      before,
      after,
    );
  }
  readonly events: LiveEvent[] = [];
  readonly eventIds: string[] = [];

  constructor(
    private db: Db,
    private identity: Pick<
      typeof s.event.$inferInsert,
      "actorId" | "via" | "at" | "op" | "proposed"
    >,
    /** The signed-in desktop app made this: each change says so. */
    private app = false,
  ) {}

  /**
   * A second record of the same operation with its own audience, flushed by
   * the caller (an accepted meeting proposal: the task for the workspace,
   * the proposal for its owner). Its events join this operation's.
   */
  sibling() {
    return new Audit(this.db, { ...this.identity }, this.app);
  }
  adopt(other: Audit) {
    this.eventIds.push(...other.eventIds);
    this.events.push(...other.events);
    for (const key of Object.keys(this.touched) as (keyof Audit["touched"])[])
      for (const id of other.touched[key]) this.touched[key].add(id);
  }

  markProposed() {
    this.identity.proposed = true;
  }

  /**
   * Who may read this operation's history and live events, fixed now: null
   * for the workspace, or the listed people. A write that touches a meeting's
   * own records must say so (see meetings/visibility.ts).
   */
  audience?: string[] | null;
  restrictTo(audience: string[] | null) {
    if (this.audience !== undefined && !same(this.audience, audience))
      throw new Error("One operation writes for one audience.");
    this.audience = audience;
  }

  async insert<E extends Entity>(
    entity: E,
    values: Insert<E>,
  ): Promise<Row<E>> {
    const table: AnyPgTable = tables[entity];
    const assignment =
      entity === "task" && "assigneeId" in values && values.assigneeId
        ? {
            assignedBy:
              "creatorId" in values ? values.creatorId : this.identity.actorId,
          }
        : {};
    const [row] = await this.db
      .insert(table)
      .values({ createdAt: this.identity.at, ...values, ...assignment })
      .returning();
    await this.guard(entity, null, row);
    this.remember(entity, null, row);
    return row as Row<E>;
  }

  async update<E extends Entity>(
    entity: E,
    before: Row<E>,
    values: Partial<Insert<E>>,
    irreversible = false,
  ): Promise<Row<E>> {
    const table: Identifiable = tables[entity];
    const assignment =
      entity === "task" &&
      "assigneeId" in values &&
      values.assigneeId !== undefined &&
      "assigneeId" in before &&
      values.assigneeId !== before.assigneeId
        ? {
            assignedBy: values.assigneeId ? this.identity.actorId : null,
            assignmentTakenAt: null,
          }
        : {};
    // A request that ends keeps only a release authorized at that moment.
    const release =
      entity === "request"
        ? await releaseAtEnd(
            this.db,
            String(this.identity.at),
            before as Row<"request">,
            values as Partial<Insert<"request">>,
          )
        : {};
    const [after] = await this.db
      .update(table)
      .set({ ...values, ...assignment, ...release })
      .where(eq(table.id, String(before.id)))
      .returning();
    await this.guard(entity, before, after);
    this.remember(entity, before, after, irreversible);
    return after as Row<E>;
  }

  async remove<E extends Entity>(
    entity: E,
    before: Row<E>,
    irreversible = false,
  ) {
    const table: Identifiable = tables[entity];
    await this.guard(entity, before, null);
    await this.db.delete(table).where(eq(table.id, String(before.id)));
    if (irreversible) {
      this.changes.push({
        entity,
        id: String(before.id),
        before: { id: before.id },
        after: null,
        irreversible: true,
      });
    } else this.remember(entity, before, null);
  }

  /** Drops a field from this operation's not yet written history (privacy deletes). */
  redact(entity: Entity, id: string, field: string) {
    for (const change of this.changes) {
      if (change.entity !== entity || change.id !== id) continue;
      if (change.before) delete change.before[field];
      if (change.after) delete change.after[field];
    }
  }

  private remember(
    entity: Entity,
    before: s.Snapshot | null,
    after: s.Snapshot | null,
    irreversible = false,
  ) {
    const row = after ?? before;
    if (row && activityEntities.has(entity)) {
      if (entity === "project") {
        this.touched.projects.add(String(row.id));
        if (after?.dormantAt && !before?.dormantAt)
          this.touched.slept.add(String(row.id));
      } else if (typeof row.projectId === "string")
        this.touched.projects.add(row.projectId);
      else if (typeof row.taskId === "string")
        this.touched.tasks.add(row.taskId);
      else if (typeof row.docId === "string") this.touched.docs.add(row.docId);
    }
    this.changes.push({
      entity,
      id: String((after ?? before)?.id),
      before: snapshot(entity, before),
      after: snapshot(entity, after),
      ...(irreversible ? { irreversible } : {}),
      ...(this.app ? { app: true as const } : {}),
    });
  }

  async flush(
    summary: string,
    revertsId?: string,
    primary?: { entity: (typeof s.event.$inferSelect)["entity"]; id: string },
    onlyPrimary = false,
  ) {
    if (!this.changes.length) return;
    const change = primary
      ? this.changes.find(
          (item) => item.entity === primary.entity && item.id === primary.id,
        )
      : this.changes[0];
    if (!change || change.entity === "doc_version")
      throw new Error("Missing primary audit entity.");
    const changes = onlyPrimary ? [change] : this.changes;
    if (this.audience === undefined && changes.some(meetingRecord))
      throw new Error("A meeting's records need an audience.");
    const audience = this.audience ?? null;
    const [record] = await this.db
      .insert(s.event)
      .values({
        ...this.identity,
        entity: change.entity,
        entityId: change.id,
        before: change.before,
        after: change.after,
        changes,
        summary,
        revertsId,
        audience,
      })
      .returning();
    await addressAgentChanges(this.db, record);
    this.eventIds.push(record.id);
    if (record.entity !== "idea_round_vote") {
      const wake = [
        change,
        ...changes.filter(
          (other) => other !== change && other.entity === "request",
        ),
      ];
      const accessChanged = changes.some(
        (item) =>
          (item.entity === "actor" &&
            (!item.after || Boolean(item.after.disabledAt))) ||
          (item.entity === "api_token" &&
            (!item.after || Boolean(item.after.revokedAt))),
      );
      for (const item of wake) {
        const { taskId, runId } = item.after ?? item.before ?? {};
        this.events.push({
          ...(audience ? { audience } : {}),
          entity: item === change ? record.entity : "request",
          id: item.id,
          op: record.op,
          actorId: record.actorId,
          ...(typeof taskId === "string" ? { taskId } : {}),
          ...(typeof runId === "string" ? { runId } : {}),
          ...(accessChanged ? { accessChanged: true } : {}),
        });
      }
    }
    this.changes = onlyPrimary ? this.changes.filter((c) => c !== change) : [];
    if (!this.changes.length) this.audience = undefined;
    return record;
  }

  /** A reversal that kept everything still counts as done, so a retry cannot remove later what it kept now. */
  async flushKept(summary: string, reverted: typeof s.event.$inferSelect) {
    const [record] = await this.db
      .insert(s.event)
      .values({
        ...this.identity,
        entity: reverted.entity,
        entityId: reverted.entityId,
        changes: [],
        summary,
        revertsId: reverted.id,
      })
      .returning();
    this.eventIds.push(record.id);
    return record;
  }

  async reverse(change: s.Change, actorKind: Row<"actor">["kind"]) {
    const { entity, id } = change;
    if (
      entity === "request" &&
      !change.before?.stoppedAt &&
      change.after?.stoppedAt &&
      !change.after.answeredAt
    )
      conflict("This request was withdrawn. Create a new request if needed.");
    if (change.irreversible) return;
    await this.guard(entity, change.after, change.before);
    if (
      entity === "key_version" ||
      entity === "key_access" ||
      entity === "key_group" ||
      entity === "key_bundle" ||
      entity === "key_lease" ||
      entity === "ssh_registration" ||
      (entity === "request" &&
        [change.before, change.after].some((row) =>
          Boolean(
            (row?.approval as { resource?: string } | undefined)?.resource,
          ),
        ))
    )
      conflict("Manage key access through key operations.");
    if (
      entity === "request" &&
      change.after?.consumedAt &&
      !change.before?.consumedAt
    )
      conflict("Consumed approval is irreversible.");
    if (
      entity === "request" &&
      (change.before?.handoff || change.after?.handoff)
    )
      conflict("Manage handoffs through request operations.");
    if (entity === "request_secret")
      conflict("Credential delivery and expiry are irreversible.");
    if (entity === "push_subscription")
      conflict("Manage push devices through the push operations.");
    if (entity === "meeting_connection")
      conflict(
        "Connect or disconnect with meeting.connect and meeting.disconnect.",
      );
    const table: Identifiable = tables[entity];
    const columns = getTableColumns(table);
    const before = keepCurrentColumns(change.before, columns);
    const after = keepCurrentColumns(change.after, columns);
    const [current] = await this.db
      .select()
      .from(table)
      .where(eq(table.id, id));
    const actual = snapshot(entity, current ?? null);
    const changed = () =>
      conflict(
        "This record changed after the event. Revert newer changes first.",
      );
    if (before && after && actual) {
      const allowed =
        actorKind === "human" &&
        (entity === "task" || entity === "doc" || entity === "idea")
          ? revertibleFields[entity]
          : undefined;
      const fields = Object.keys({ ...before, ...after }).filter(
        (key) =>
          !bookkeepingFields.has(key) && !sameSnapshot(before[key], after[key]),
      );
      const perField = allowed && fields.every((key) => allowed.has(key));
      const { id: _id, ...original } = before;
      let values = original;
      if (perField) {
        for (const key of fields)
          if (!sameSnapshot(actual[key], after[key])) changed();
        values = Object.fromEntries(
          fields
            .filter((key) => Object.hasOwn(before, key))
            .map((key) => [key, before[key]]),
        );
        values.updatedAt = this.identity.at;
        if (entity === "doc") {
          values.updatedAt = new Date(
            Math.max(
              Date.parse(this.identity.at),
              Date.parse(String(actual.updatedAt)) + 1,
            ),
          ).toISOString();
          values.updatedBy = this.identity.actorId ?? actual.updatedBy;
        }
      } else if (!matchesRecordedRow(actual, after, columns)) changed();
      const [row] = await this.db
        .update(table)
        .set(values)
        .where(eq(table.id, id))
        .returning();
      this.remember(entity, actual, row);
      return;
    }

    if (!matchesRecordedRow(actual, after, columns)) changed();
    if (!before) {
      if (entity === "file") {
        // Keep the bytes available to undo an upload revert without copying them into history.
        const [row] = await this.db
          .update(s.file)
          .set({ deletedAt: this.identity.at })
          .where(eq(s.file.id, id))
          .returning();
        this.remember(entity, actual, row);
      } else if (entity === "routine_run" && actual?.scheduledOn) {
        // Keep the Berlin slot consumed while undoing the task and its assignment.
        await this.update("routine_run", current as Row<"routine_run">, {
          taskId: null,
          skipped: "reverted",
        });
      } else if (entity === "doc_version") {
        // Versions are history; undoing the change they record keeps them.
      } else if (entity === "doc_entry") {
        await this.update("doc_entry", current as Row<"doc_entry">, {
          reviewState: "reverted",
        });
      } else if (entity === "doc_suggestion") {
        if (!actual?.resolvedAt)
          await this.update(
            "doc_suggestion",
            current as Row<"doc_suggestion">,
            {
              resolvedAt: this.identity.at,
              resolution: "reverted",
            },
          );
      } else if (entity === "doc") {
        // A page is archived, never deleted: its history and links stay.
        if (!actual?.archivedAt)
          await this.update("doc", current as Row<"doc">, {
            archivedAt: this.identity.at,
          });
      } else {
        await assertNoDependents(this.db, entity, id);
        await this.db.delete(table).where(eq(table.id, id));
        this.remember(entity, actual, null);
      }
      return;
    }
    const [row] = await this.db.insert(table).values(before).returning(columns);
    await this.guard(entity, null, row);
    this.remember(entity, null, row);
  }
}

function keepCurrentColumns(
  recorded: s.Snapshot | null,
  columns: Record<string, AnyPgColumn>,
) {
  if (!recorded) return null;
  return Object.fromEntries(
    Object.entries(recorded).filter(([key]) => Object.hasOwn(columns, key)),
  );
}

function matchesRecordedRow(
  actual: s.Snapshot | null,
  recorded: s.Snapshot | null,
  columns: Record<string, AnyPgColumn>,
) {
  if (!actual || !recorded) return actual === recorded;
  const expected = { ...recorded };
  // Use the audited row's keys so deliberately excluded columns stay excluded.
  for (const key of Object.keys(actual)) {
    if (Object.hasOwn(expected, key)) continue;
    const value = columns[key].default;
    expected[key] = is(value, SQL) ? null : (value ?? null);
  }
  return sameSnapshot(actual, expected);
}

async function hasRow(
  db: Db,
  table: Identifiable,
  column: unknown,
  id: string,
): Promise<boolean> {
  const [row] = await db
    .select({ id: table.id })
    .from(table)
    .where(eq(column as typeof table.id, id))
    .limit(1);
  return Boolean(row);
}

async function assertNoDependents(db: Db, entity: Entity, id: string) {
  const checks: Array<[string, Identifiable, unknown]> =
    entity === "idea"
      ? [
          ["assumptions", s.assumption, s.assumption.ideaId],
          ["experiments", s.experiment, s.experiment.ideaId],
          ["evidence", s.evidence, s.evidence.ideaId],
          ["votes", s.ideaVote, s.ideaVote.ideaId],
          ["ratings", s.ideaRating, s.ideaRating.ideaId],
          ["round ballots", s.ideaRoundVote, s.ideaRoundVote.ideaId],
          ["comments", s.ideaComment, s.ideaComment.ideaId],
          ["tasks", s.task, s.task.ideaId],
          ["inbox items", s.inboxItem, s.inboxItem.ideaId],
        ]
      : entity === "idea_round"
        ? [["round ballots", s.ideaRoundVote, s.ideaRoundVote.roundId]]
        : entity === "experiment"
          ? [
              ["evidence", s.evidence, s.evidence.experimentId],
              ["tasks", s.task, s.task.experimentId],
              ["inbox items", s.inboxItem, s.inboxItem.experimentId],
            ]
          : entity === "assumption"
            ? [["evidence", s.evidence, s.evidence.assumptionId]]
            : entity === "playbook"
              ? [["experiments", s.experiment, s.experiment.playbookId]]
              : [];
  if (checks.length === 0) return;
  const found: string[] = [];
  for (const [label, table, column] of checks) {
    if (await hasRow(db, table, column, id)) found.push(label);
  }
  if (entity === "assumption") {
    const [linkedExp] = await db
      .select({ id: s.experiment.id })
      .from(s.experiment)
      .where(sql`${id} = any(${s.experiment.assumptionIds})`)
      .limit(1);
    if (linkedExp) found.push("experiments");
  }
  if (found.length > 0) {
    conflict(
      `Cannot undo ${entity} creation while dependent ${found.join(", ")} exist. Remove or revert them first.`,
    );
  }
}

function sameSnapshot(left: unknown, right: unknown): boolean {
  if (left === right) return true;
  if (!left || !right || typeof left !== "object" || typeof right !== "object")
    return false;
  const keys = Object.keys(left);
  return (
    keys.length === Object.keys(right).length &&
    keys.every(
      (key) =>
        Object.hasOwn(right, key) &&
        sameSnapshot((left as s.Snapshot)[key], (right as s.Snapshot)[key]),
    )
  );
}

export function publicSnapshot(
  value: s.Snapshot | null,
  money = false,
  entity?: string,
  viewerId?: string,
  runOutputReadable = true,
) {
  if (!value) return null;
  const { tokenHash: _tokenHash, email: _emailBlock, ...rest } = value;
  // An agent_run snapshot saved before a field became internal loses it here.
  const data =
    !entity || entity === "source"
      ? (({ text: _sourceText, ...clean }) => clean)(rest)
      : entity === "agent_run"
        ? (snapshot("agent_run", rest, runOutputReadable) as s.Snapshot)
        : rest;
  if (entity === "request" && data.handoff)
    data.handoff = publicHandoff(data.handoff as s.Snapshot);
  if (entity === "request" && data.approval && data.ownerId !== viewerId)
    data.approval = redactKeyReview(
      data.approval as typeof s.request.$inferSelect.approval,
    );
  if (money) return data;
  const {
    hourlyRateCents: _hourly,
    budgetCents: _budgetCents,
    rateCents: _rate,
    costRateCents: _cost,
    defaultRateCents: _default,
    inviteEmail: _email,
    importFingerprint: _fingerprint,
    importRateCents: _importRate,
    importCostRateCents: _importCost,
    invoiceAmountCents: _invoiceAmount,
    aiBudgetCents: _aiBudget,
    aiTierModels: _aiPins,
    aiNotices: _aiNotices,
    aiProblem: _aiProblem,
    aiProblemAt: _aiProblemAt,
    ...visible
  } = data;
  return visible;
}
