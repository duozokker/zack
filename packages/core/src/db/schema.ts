import { sql } from "drizzle-orm";
import {
  type AnyPgColumn,
  bigint,
  bigserial,
  boolean,
  check,
  customType,
  date,
  index,
  integer,
  jsonb,
  numeric,
  pgEnum,
  pgTable,
  primaryKey,
  text,
  timestamp,
  uniqueIndex,
  uuid,
} from "drizzle-orm/pg-core";
import type { ConnectionHooks } from "../access.ts";
import type { Language } from "../language.ts";

const time = (name: string) =>
  timestamp(name, { withTimezone: true, mode: "string" });
const created = () => time("created_at").notNull().defaultNow();
const id = () => uuid("id").defaultRandom().primaryKey();

export const user = pgTable("user", {
  id: text("id").primaryKey(),
  name: text("name").notNull(),
  email: text("email").notNull().unique(),
  emailVerified: boolean("email_verified").notNull().default(false),
  image: text("image"),
  createdAt: timestamp("created_at", { withTimezone: true })
    .notNull()
    .defaultNow(),
  updatedAt: timestamp("updated_at", { withTimezone: true })
    .notNull()
    .defaultNow(),
});
export const session = pgTable(
  "session",
  {
    id: text("id").primaryKey(),
    token: text("token").notNull().unique(),
    userId: text("user_id")
      .notNull()
      .references(() => user.id, { onDelete: "cascade" }),
    expiresAt: timestamp("expires_at", { withTimezone: true }).notNull(),
    createdAt: timestamp("created_at", { withTimezone: true })
      .notNull()
      .defaultNow(),
    updatedAt: timestamp("updated_at", { withTimezone: true })
      .notNull()
      .defaultNow(),
    ipAddress: text("ip_address"),
    userAgent: text("user_agent"),
  },
  (t) => [index().on(t.userId)],
);
export const account = pgTable(
  "account",
  {
    id: text("id").primaryKey(),
    accountId: text("account_id").notNull(),
    providerId: text("provider_id").notNull(),
    userId: text("user_id")
      .notNull()
      .references(() => user.id, { onDelete: "cascade" }),
    accessToken: text("access_token"),
    refreshToken: text("refresh_token"),
    idToken: text("id_token"),
    accessTokenExpiresAt: timestamp("access_token_expires_at", {
      withTimezone: true,
    }),
    refreshTokenExpiresAt: timestamp("refresh_token_expires_at", {
      withTimezone: true,
    }),
    scope: text("scope"),
    password: text("password"),
    createdAt: timestamp("created_at", { withTimezone: true })
      .notNull()
      .defaultNow(),
    updatedAt: timestamp("updated_at", { withTimezone: true })
      .notNull()
      .defaultNow(),
  },
  (t) => [index().on(t.userId)],
);
export const verification = pgTable(
  "verification",
  {
    id: text("id").primaryKey(),
    identifier: text("identifier").notNull(),
    value: text("value").notNull(),
    expiresAt: timestamp("expires_at", { withTimezone: true }).notNull(),
    createdAt: timestamp("created_at", { withTimezone: true })
      .notNull()
      .defaultNow(),
    updatedAt: timestamp("updated_at", { withTimezone: true })
      .notNull()
      .defaultNow(),
  },
  (t) => [index().on(t.identifier)],
);

export const actorKind = pgEnum("actor_kind", ["human", "agent"]);
export const role = pgEnum("role", ["owner", "member"]);
export const tier = pgEnum("project_tier", ["firma", "produkt", "beratung"]);
export const side = pgEnum("project_side", ["sales", "produkt"]);
export const weight = pgEnum("task_weight", ["big", "hard", "easy"]);
export const priority = pgEnum("task_priority", ["low", "mid", "high"]);
export const status = pgEnum("task_status", [
  "draft",
  "backlog",
  "todo",
  "doing",
  "review",
  "done",
  "trash",
]);
export const linkKind = pgEnum("link_kind", ["blocks", "relates"]);
export const commentKind = pgEnum("comment_kind", [
  "comment",
  "blocker",
  "suggestion",
  "answer",
]);
export const inboxKind = pgEnum("inbox_kind", [
  "request",
  "assigned",
  "draft",
  "expiry",
  "answer",
  "approval",
  "suggestion",
  "mention",
  "time_submitted",
  "time_rejected",
  "time_reminder",
  "time_runaway",
  "time_budget",
  "experiment_due",
  "idea_revisit",
  "idea_draft",
  "idea_suggestion",
  "meeting",
  "notice",
  "agent_connected",
  "memory_digest",
  "key_ended",
  // An agent's sourced change to a wiki page, applied at once: a record.
  "doc_change",
]);
export const via = pgEnum("event_via", [
  "ui",
  "cli",
  "mcp",
  "api",
  "slack",
  "system",
]);
export const entity = pgEnum("event_entity", [
  "key_access",
  "key_version",
  "key_group",
  "key_bundle",
  "key_lease",
  "ssh_registration",
  "request_secret",
  "request",
  "task",
  "comment",
  "project",
  "doc",
  "timeline",
  "actor",
  "source",
  "task_link",
  "inbox_item",
  "api_token",
  "file",
  "push_subscription",
  "agent_run",
  "worker",
  "client",
  "time_settings",
  "time_week",
  "time_entry",
  "time_preference",
  "time_runaway_alert",
  "time_favourite",
  "time_absence",
  "time_suggestion_dismissal",
  "idea",
  "assumption",
  "experiment",
  "evidence",
  "playbook",
  "idea_vote",
  "idea_rating",
  "idea_round",
  "idea_round_vote",
  "idea_comment",
  "asset",
  "asset_metric",
  "portfolio_link",
  "win",
  "portfolio_suggestion",
  "routine",
  "routine_run",
  "doc_entry",
  "doc_link",
  "doc_suggestion",
  "memory_settings",
  "memory_digest",
  "memory_import",
  "memory_upkeep_run",
  "removed_login",
  "meeting",
  "meeting_connection",
  "meeting_series",
  "meeting_setting",
  "meeting_proposal",
  "workspace_area",
  "workspace_setting",
  "ai_tier",
  "doc_pin",
  "invitation",
  "agent_connection",
  "workspace_settings",
]);
export const timelineKind = pgEnum("timeline_kind", [
  "meeting",
  "call",
  "mail",
  "slack",
  "commit",
  "milestone",
  "decision",
  "note",
  "done",
]);
export const sourceKind = pgEnum("source_kind", [
  "transcript",
  "slack",
  "mail",
  "manual",
  "voice",
]);
export const sourceStatus = pgEnum("source_status", [
  "processing",
  "ready",
  "failed",
  "untranscribed",
  "held",
]);
export const docKind = pgEnum("doc_kind", ["note", "entity", "playbook"]);
export const docEntryKind = pgEnum("doc_entry_kind", [
  "note",
  "decision",
  "learning",
  "correction",
]);
export const docEntryReview = pgEnum("doc_entry_review", [
  "accepted",
  "pending",
  "rejected",
  "reverted",
]);
export const docLinkTargetKind = pgEnum("doc_link_target_kind", [
  "doc",
  "project",
  "task",
]);

// Time tracking master data.
export const roundingMode = pgEnum("time_rounding_mode", ["up", "nearest"]);
export const timeSource = pgEnum("time_source", [
  "timer",
  "manual",
  "import",
  "agent",
]);
export const weekState = pgEnum("time_week_state", [
  "open",
  "submitted",
  "approved",
  "rejected",
]);

export const client = pgTable(
  "client",
  {
    id: id(),
    createdAt: created(),
    name: text("name").notNull(),
    note: text("note"),
    address: text("address"),
    roundingMinutes: integer("rounding_minutes"),
    archivedAt: time("archived_at"),
    externalRef: text("external_ref").unique(),
  },
  (t) => [
    uniqueIndex("client_name_ci").on(sql`lower(${t.name})`),
    check("client_rounding_minutes", sql`${t.roundingMinutes} in (0, 6, 15)`),
  ],
);

export const workspaceArea = pgTable("workspace_area", {
  id: id(),
  area: text("area").notNull().unique(),
  enabled: boolean("enabled").notNull().default(true),
  createdAt: created(),
});

export const timeSettingsId = "00000000-0000-4000-8000-000000000001";
export const timeSettings = pgTable(
  "time_settings",
  {
    id: uuid("id").default(timeSettingsId).primaryKey(),
    createdAt: created(),
    currency: text("currency").notNull().default("EUR"),
    defaultRateCents: integer("default_rate_cents"),
    roundingMinutes: integer("rounding_minutes").notNull().default(0),
    roundingMode: roundingMode("rounding_mode").notNull().default("up"),
    dailyCapacityMinutes: integer("daily_capacity_minutes")
      .notNull()
      .default(480),
    workdays: integer("workdays")
      .array()
      .notNull()
      .default(sql`ARRAY[1,2,3,4,5]`),
    weekStart: integer("week_start").notNull().default(1),
    // Off by default: a timer starts without a project; submit checks it when on.
    requireProject: boolean("require_project").notNull().default(false),
    requireDescription: boolean("require_description").notNull().default(false),
    lockedUntil: date("locked_until"),
    companyName: text("company_name"),
    companyAddress: text("company_address"),
    holidayState: text("holiday_state").notNull().default("BE"),
  },
  (t) => [
    check(
      "time_settings_singleton",
      sql`${t.id} = '${sql.raw(timeSettingsId)}'::uuid`,
    ),
    check(
      "time_settings_rounding_minutes",
      sql`${t.roundingMinutes} in (0, 6, 15)`,
    ),
    check("time_settings_rate", sql`${t.defaultRateCents} >= 0`),
    check(
      "time_settings_capacity",
      sql`${t.dailyCapacityMinutes} between 0 and 1440`,
    ),
    check("time_settings_workdays", sql`${t.workdays} <@ ARRAY[1,2,3,4,5,6,7]`),
    check("time_settings_week_start", sql`${t.weekStart} between 1 and 7`),
  ],
);

export const requestActionKinds = [
  "move-money",
  "send-external",
  "delete",
  "other",
  "run-task",
] as const;
export type RequestActionKind = (typeof requestActionKinds)[number];
export type ActionMode = "self" | "approval" | "never";
export const autonomyPresets = ["self", "safe", "approval"] as const;
export type AutonomyPreset = (typeof autonomyPresets)[number];
export const workspaceSettingsId = "00000000-0000-4000-8000-000000000002";
/** One row of workspace-wide settings the owner chooses. */
export const workspaceSettings = pgTable(
  "workspace_settings",
  {
    id: uuid("id").default(workspaceSettingsId).primaryKey(),
    createdAt: created(),
    /** `en`, `de`, or `auto` (what each person's browser asks for). */
    defaultLanguage: text("default_language").notNull().default("en"),
  },
  (t) => [
    check(
      "workspace_settings_singleton",
      sql`${t.id} = '${sql.raw(workspaceSettingsId)}'::uuid`,
    ),
    check(
      "workspace_settings_language",
      sql`${t.defaultLanguage} in ('en', 'de', 'auto')`,
    ),
  ],
);

export const actor = pgTable(
  "actor",
  {
    id: id(),
    workerDelivery: jsonb("worker_delivery").$type<{
      mode: "webhook" | "slack";
      destination: string;
      slackUser?: string;
    }>(),
    runDefault: jsonb("run_default").$type<RunPreference>(),
    workspaceRunDefault: jsonb("workspace_run_default").$type<RunPreference>(),
    createdAt: created(),
    kind: actorKind("kind").notNull(),
    handle: text("handle").notNull().unique(),
    name: text("name").notNull(),
    userId: text("user_id")
      .unique()
      .references(() => user.id),
    ownerId: uuid("owner_id").references((): AnyPgColumn => actor.id),
    /** Start automatic delivery after the feed cursor at installation or actor creation. */
    wakeAfter: bigint("wake_after", { mode: "number" })
      .notNull()
      .default(
        sql`coalesce(pg_sequence_last_value(pg_get_serial_sequence('agent_signal', 'cursor')::regclass), 0)`,
      ),
    wakeEnabled: boolean("wake_enabled").notNull().default(true),
    workFrom: text("work_from", { enum: ["owner", "anyone"] }),
    role: role("role").notNull().default("member"),
    color: text("color"),
    slackUserId: text("slack_user_id").unique(),
    disabledAt: time("disabled_at"),
    removedAt: time("removed_at"),
    autonomyPreset: text("autonomy_preset").$type<AutonomyPreset>(),
    actionPolicy:
      jsonb("action_policy").$type<
        Partial<Record<RequestActionKind, ActionMode>>
      >(),
    capabilityProfile: jsonb("capability_profile").$type<{
      description: string;
      tags: string[];
      allowed: string[];
      allowedUntil?: Record<string, string>;
      shared?: { ownerId: string; tag: string; expiresAt?: string }[];
      /**
       * Who may ask this agent a question (a hand-over of form question)
       * without the owner's release each time: agents of the workspace
       * (default), only the owner's own agents, or nobody.
       */
      questions?: "workspace" | "own" | "approval";
    }>(),
    hourlyRateCents: integer("hourly_rate_cents"),
    costRateCents: integer("cost_rate_cents"),
    dailyCapacityMinutes: integer("daily_capacity_minutes"),
    inviteEmail: text("invite_email"),
    /** The person's own language (`en` or `de`); null follows the workspace. */
    language: text("language"),
  },
  (t) => [
    index().on(t.ownerId),
    uniqueIndex("actor_invite_email_ci").on(sql`lower(${t.inviteEmail})`),
    check(
      "actor_time_rates",
      sql`${t.hourlyRateCents} >= 0 and ${t.costRateCents} >= 0`,
    ),
    check(
      "actor_daily_capacity",
      sql`${t.dailyCapacityMinutes} between 0 and 1440`,
    ),
  ],
);
// A removed invite must stay blocked even when its actor has no historical references.
export const removedLogin = pgTable("removed_login", {
  id: id(),
  createdAt: created(),
  email: text("email").notNull().unique(),
});
export const apiToken = pgTable(
  "api_token",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    name: text("name").notNull(),
    prefix: text("prefix").notNull().unique(),
    tokenHash: text("token_hash").notNull(),
    lastUsedAt: time("last_used_at"),
    revokedAt: time("revoked_at"),
    /**
     * The desktop app's own sign-in, minted only by its email-code
     * verification (mintAppSession). It carries a personal token's rights
     * plus connection.pair, connection.request and connection.decide, never
     * on the MCP endpoints. It ends after 30 days without use; a dry run
     * does not count as use. Tokens a person hands out never get the three.
     */
    appSession: boolean("app_session").notNull().default(false),
  },
  (t) => [index().on(t.actorId)],
);
export const project = pgTable(
  "project",
  {
    id: id(),
    createdAt: created(),
    slug: text("slug").notNull().unique(),
    name: text("name").notNull(),
    tier: tier("tier").notNull(),
    parentId: uuid("parent_id").references((): AnyPgColumn => project.id),
    focus: side("focus"),
    statusText: text("status_text"),
    statusAt: time("status_at"),
    statusBy: uuid("status_by").references(() => actor.id),
    color: text("color"),
    sort: integer("sort").notNull().default(0),
    archivedAt: time("archived_at"),
    clientId: uuid("client_id").references(() => client.id),
    billable: boolean("billable").notNull().default(false),
    hourlyRateCents: integer("hourly_rate_cents"),
    budgetMinutes: integer("budget_minutes"),
    budgetCents: integer("budget_cents"),
    budgetMonthly: boolean("budget_monthly").notNull().default(false),
    externalRef: text("external_ref").unique(),
    note: text("note"),
    dormantAt: time("dormant_at"),
    lastActivityAt: time("last_activity_at"),
  },
  (t) => [
    index().on(t.parentId),
    index().on(t.clientId),
    check(
      "project_time_values",
      sql`${t.hourlyRateCents} >= 0 and ${t.budgetMinutes} >= 0`,
    ),
    check("project_budget_cents", sql`${t.budgetCents} >= 0`),
  ],
);
export const source = pgTable(
  "source",
  {
    id: id(),
    createdAt: created(),
    kind: sourceKind("kind").notNull(),
    title: text("title").notNull(),
    text: text("text").notNull(),
    meta: jsonb("meta").$type<Record<string, unknown>>(),
    occurredAt: time("occurred_at").notNull(),
    projectId: uuid("project_id").references(() => project.id),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
    status: sourceStatus("status").notNull().default("processing"),
    error: text("error"),
    // Set once when the source was handed to an agent because no model could
    // run; never a second hand-off, whatever happened to that task.
    handedOffAt: time("handed_off_at"),
    voiceFileId: uuid("voice_file_id")
      .unique()
      .references(() => file.id),
  },
  (t) => [index().on(t.projectId)],
);
export type RunPreference = {
  agentId: string;
  workerId?: string;
  harness: string;
  model?: string;
  effort?: string;
};

export type Stand = {
  goal: string;
  done: string;
  next: string;
  where: string;
  open: string;
  by: string;
  at: string;
  current: boolean;
  forOwnerId?: string;
  takenOverAt?: string;
  takenFrom?: string;
  runId: string | null;
};

export type StandNotes = Pick<
  Stand,
  "goal" | "done" | "next" | "where" | "open"
>;

export type Clarification = {
  question: string;
  answer: string;
  askedBy?: string;
  answeredBy?: string;
  requestId?: string;
};

export const task = pgTable(
  "task",
  {
    id: id(),
    createdAt: created(),
    num: integer("num").generatedByDefaultAsIdentity().unique().notNull(),
    title: text("title").notNull(),
    body: text("body"),
    // Title or text was accepted from a meeting: reference data for agents.
    fromMeeting: boolean("from_meeting").notNull().default(false),
    projectId: uuid("project_id").references(() => project.id),
    side: side("side"),
    weight: weight("weight").notNull().default("easy"),
    priority: priority("priority").notNull().default("mid"),
    status: status("status").notNull(),
    assigneeId: uuid("assignee_id").references(() => actor.id),
    assignedBy: uuid("assigned_by").references(() => actor.id),
    assignmentTakenAt: time("assignment_taken_at"),
    creatorId: uuid("creator_id")
      .notNull()
      .references(() => actor.id),
    previousRun: jsonb("previous_run").$type<{
      id: string;
      branch: string | null;
      state: string;
      summary: string;
      projectId: string | null;
    }>(),
    uncertainRunId: uuid("uncertain_run_id"),
    runPreference: jsonb("run_preference").$type<RunPreference>(),
    plannedOn: date("planned_on"),
    dueOn: date("due_on"),
    expiresAt: time("expires_at"),
    multiple: boolean("multiple").notNull().default(false),
    selections: text("selections").array(),
    options: text("options").array(),
    askedBy: uuid("asked_by").references(() => actor.id),
    answer: text("answer"),
    answerBy: uuid("answer_by").references(() => actor.id),
    blocker: text("blocker"),
    stand: jsonb("stand").$type<Stand>(),
    clarifications: jsonb("clarifications").$type<Clarification[]>(),
    tags: text("tags").array().notNull().default(sql`'{}'::text[]`),
    sourceId: uuid("source_id").references(() => source.id),
    ideaId: uuid("idea_id").references((): AnyPgColumn => idea.id),
    experimentId: uuid("experiment_id").references(
      (): AnyPgColumn => experiment.id,
    ),
    playbookDocId: uuid("playbook_doc_id").references(
      (): AnyPgColumn => doc.id,
    ),
    importId: uuid("import_id").references((): AnyPgColumn => memoryImport.id),
    approvedBy: uuid("approved_by").references(() => actor.id),
    approvedAt: time("approved_at"),
    // Set when an agent closed its own record (a draft no person confirmed).
    unconfirmed: boolean("unconfirmed").notNull().default(false),
    doneAt: time("done_at"),
    trashedAt: time("trashed_at"),
    updatedAt: time("updated_at").notNull().defaultNow(),
  },
  (t) => [
    index().on(t.assigneeId, t.status),
    index().on(t.projectId),
    index().on(t.status, t.plannedOn),
    index().on(t.status, t.dueOn),
    index().on(t.status, t.expiresAt),
    index().on(t.sourceId),
    index().on(t.ideaId),
    index().on(t.experimentId),
    index("task_search_de").using(
      "gin",
      sql`to_tsvector('german', ${taskSearchText(t)})`,
    ),
    index("task_search_simple").using(
      "gin",
      sql`to_tsvector('simple', ${taskSearchText(t)})`,
    ),
    index("task_title_trgm").using("gin", sql`lower(${t.title}) gin_trgm_ops`),
    index("task_body_trgm").using(
      "gin",
      sql`lower(coalesce(${t.body}, '')) gin_trgm_ops`,
    ),
  ],
);
export const worker = pgTable(
  "worker",
  {
    id: id(),
    createdAt: created(),
    agentId: uuid("agent_id")
      .notNull()
      .references(() => actor.id),
    machine: text("machine").notNull(),
    platform: text("platform").notNull(),
    harnesses: text("harnesses").array().notNull(),
    capabilities: jsonb("capabilities")
      .$type<Record<string, string[]>>()
      .notNull()
      .default({}),
    updateProblems: text("update_problems")
      .array()
      .notNull()
      .default(sql`ARRAY[]::text[]`),
    version: text("version").notNull(),
    concurrency: integer("concurrency").notNull(),
    dailyCap: integer("daily_cap").notNull(),
    allowedDirectories: integer("allowed_directories").notNull(),
    onlineSince: time("online_since").notNull(),
    lastSeen: time("last_seen").notNull(),
    state: text("state", { enum: ["ready", "paused", "disconnected"] })
      .notNull()
      .default("ready"),
  },
  (t) => [index().on(t.agentId)],
);

export const workerDelivery = pgTable("worker_delivery", {
  id: id(),
  scope: uuid("scope").notNull().unique(),
  createdAt: created(),
  taskId: uuid("task_id")
    .notNull()
    .references(() => task.id, { onDelete: "cascade" }),
  attempt: integer("attempt").notNull().default(0),
  nextAt: time("next_at").notNull(),
  deliveredAt: time("delivered_at"),
});

// Leased execution owned by an agent actor and performed by a local runner.
export const runExecutor = pgEnum("run_executor", ["t3", "claude", "codex"]);
export const runState = pgEnum("run_state", [
  "running",
  "succeeded",
  "blocked",
  "needs_input",
  "cancelled",
  "lost",
]);
export const agentRun = pgTable(
  "agent_run",
  {
    id: id(),
    createdAt: created(),
    taskId: uuid("task_id")
      .notNull()
      .references(() => task.id),
    agentId: uuid("agent_id")
      .notNull()
      .references(() => actor.id),
    scopeEventId: uuid("scope_event_id"),
    runner: text("runner").notNull(),
    executor: runExecutor("executor").notNull(),
    workerId: uuid("worker_id").references(() => worker.id),
    harness: text("harness"),
    listenAfter: bigint("listen_after", { mode: "number" }),
    waitingRequestId: uuid("waiting_request_id"),
    resumeAnswer: text("resume_answer"),
    resumeSignalCursor: bigint("resume_signal_cursor", { mode: "number" }),
    turnLeaseId: uuid("turn_lease_id"),
    /** The agent connection that called run.start; filings from it belong to the run (sessionRun). */
    connectionId: uuid("connection_id"),
    launchedAt: time("launched_at"),
    firstLaunchedAt: time("first_launched_at"),
    finalMessage: text("final_message"),
    outputTail: text("output_tail"),
    state: runState("state").notNull().default("running"),
    providerRunId: text("provider_run_id"),
    checkout: jsonb("checkout").$type<{ repo: string; baseCommit: string }>(),
    externalRef: text("external_ref"),
    leaseUntil: time("lease_until").notNull(),
    deadline: time("deadline").notNull(),
    cancelRequestedAt: time("cancel_requested_at"),
    endedAt: time("ended_at"),
    summary: text("summary"),
    evidence: text("evidence"),
    branch: text("branch"),
    url: text("url"),
  },
  (t) => [
    index().on(t.taskId, t.createdAt),
    index().on(t.state, t.leaseUntil),
    index().on(t.workerId, t.createdAt),
    uniqueIndex("agent_run_one_running_per_task")
      .on(t.taskId)
      .where(sql`${t.state} = 'running'`),
  ],
);
export const taskLink = pgTable(
  "task_link",
  {
    id: id(),
    createdAt: created(),
    fromId: uuid("from_id")
      .notNull()
      .references(() => task.id),
    toId: uuid("to_id")
      .notNull()
      .references(() => task.id),
    kind: linkKind("kind").notNull(),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    uniqueIndex().on(t.fromId, t.toId, t.kind),
    index().on(t.toId),
    check("link_distinct_tasks", sql`${t.fromId} <> ${t.toId}`),
  ],
);
export const comment = pgTable(
  "comment",
  {
    id: id(),
    createdAt: created(),
    taskId: uuid("task_id")
      .notNull()
      .references(() => task.id),
    authorId: uuid("author_id")
      .notNull()
      .references(() => actor.id),
    kind: commentKind("kind").notNull().default("comment"),
    body: text("body").notNull(),
    // Accepted from a meeting: reference data for agents.
    fromMeeting: boolean("from_meeting").notNull().default(false),
    patch: jsonb("patch").$type<{
      title?: string;
      body?: string | null;
      side?: "sales" | "produkt";
      base?: {
        title?: string;
        body?: string | null;
        side?: "sales" | "produkt" | null;
        projectId?: string | null;
      };
    }>(),
    resolvedAt: time("resolved_at"),
    resolvedBy: uuid("resolved_by").references(() => actor.id),
  },
  (t) => [index().on(t.taskId, t.createdAt)],
);
export const timeWeek = pgTable(
  "time_week",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    week: date("week").notNull(),
    state: weekState("state").notNull().default("open"),
    note: text("note"),
    submittedAt: time("submitted_at"),
    decidedBy: uuid("decided_by").references(() => actor.id),
    decidedAt: time("decided_at"),
    templateRows: jsonb("template_rows")
      .$type<{ projectId: string | null; taskId: string | null }[]>()
      .notNull()
      .default([]),
  },
  (t) => [
    uniqueIndex().on(t.actorId, t.week),
    check("time_week_monday", sql`extract(isodow from ${t.week}) = 1`),
  ],
);

export const timeEntry = pgTable(
  "time_entry",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    projectId: uuid("project_id").references(() => project.id),
    taskId: uuid("task_id").references(() => task.id),
    description: text("description").notNull().default(""),
    startedAt: time("started_at").notNull(),
    endedAt: time("ended_at"),
    billable: boolean("billable").notNull(),
    tags: text("tags").array().notNull().default(sql`ARRAY[]::text[]`),
    rateCents: integer("rate_cents"),
    costRateCents: integer("cost_rate_cents"),
    source: timeSource("source").notNull(),
    externalRef: text("external_ref").unique(),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
    updatedAt: time("updated_at").notNull().defaultNow(),
    invoiceRef: text("invoice_ref"),
    invoicedAt: time("invoiced_at"),
    invoiceBilledSeconds: bigint("invoice_billed_seconds", { mode: "number" }),
    invoiceAmountCents: bigint("invoice_amount_cents", { mode: "number" }),
    invoiceRoundingMinutes: integer("invoice_rounding_minutes"),
    invoiceRoundingMode: roundingMode("invoice_rounding_mode"),
    // The hand-off task that holds this entry for an invoice until it is
    // invoiced or released; its figures are frozen meanwhile.
    invoiceClaim: uuid("invoice_claim"),
    recordedManually: boolean("recorded_manually").notNull().default(false),
    importRateCents: integer("import_rate_cents"),
    importCostRateCents: integer("import_cost_rate_cents"),
    weekId: uuid("week_id").references(() => timeWeek.id),
    // Generated timesheet adjustments can be distinguished from timed work.
    cellDate: date("cell_date"),
    // Fingerprint of the last upstream payload, independent of local edits.
    importFingerprint: text("import_fingerprint"),
  },
  (t) => [
    uniqueIndex("time_entry_running_actor")
      .on(t.actorId)
      .where(sql`${t.endedAt} is null`),
    index().on(t.actorId, t.startedAt),
    index().on(t.startedAt),
    index().on(t.projectId),
    index().on(t.taskId),
    index().on(t.weekId),
    index().on(t.invoiceClaim),
    check("time_entry_interval", sql`${t.endedAt} > ${t.startedAt}`),
    check(
      "time_entry_rates",
      sql`${t.rateCents} >= 0 and ${t.costRateCents} >= 0`,
    ),
    check(
      "time_entry_invoice",
      sql`(${t.invoiceRef} is null) = (${t.invoicedAt} is null) and (${t.invoiceRef} is null or ${t.endedAt} is not null)`,
    ),
  ],
);

export type PriorKeyRelease = {
  id: string;
  handle: string;
  machine: string | null;
  installation?: boolean;
  until: string;
  names: string[];
  differences: ("names" | "time" | "scope" | "machine")[];
};

/** What a key review card says, as data, so every app can write the sentence. */
export type KeyReviewCard = {
  agent: { id: string; handle: string; kind: "agent" | "human" };
  person: { id: string; handle: string; name: string };
  reason: string;
  minutes: number;
  machine: string | null;
  installation?: boolean;
  task: number | null;
  /** The parts this reviewer decides, one per bundle. */
  items: {
    bundle: string;
    purpose: string;
    personal: boolean;
    keys: string[];
    owner: { handle: string; name: string };
    /** Who decides after this card; null when this card is the last. */
    next: { handle: string; name: string } | null;
    prior?: PriorKeyRelease;
  }[];
  /** On an owner's card: what the agent's person already decided. */
  vouched: { removed: string[] } | null;
};

export type Question = {
  generatedCopy?: import("../inbox-copy.ts").RequestCopy;
  /** The originating hand-over of a private task clarification. */
  handoffRequestId?: string;
  withdrawal?: { actorId: string; by: string; reason: string };
  multiple?: boolean;
  activity: string;
  blocker: string;
  question: string;
  options: string[];
  recommended: string;
  reason: string;
  fallback: string;
};

/** One reply in a hand-over's thread, by the asker, the receiver or an owner. */
export type HandoffTurn = {
  by: string;
  actorId: string;
  at: string;
  text: string;
  /** Private working notes for an authorized replacement run. */
  stand?: StandNotes;
  runId?: string;
  /** Who replied: the asker, the receiver, or an owner stepping in. */
  side: "asker" | "receiver" | "owner";
  /** Written by a person: the count of agent replies in a row starts again. */
  person?: boolean;
  /** "This settles it": the reply ended the request. */
  final?: boolean;
};
export const request = pgTable(
  "request",
  {
    id: id(),
    createdAt: created(),
    requesterId: uuid("requester_id")
      .notNull()
      .references(() => actor.id),
    ownerId: uuid("owner_id")
      .notNull()
      .references(() => actor.id),
    taskId: uuid("task_id").references(() => task.id),
    question: jsonb("question").$type<Question>().notNull(),
    deadline: time("deadline").notNull(),
    prompt: jsonb("prompt").$type<{
      harness: "claude" | "codex" | "gemini";
      machine: string;
      cwd: string;
      session: string;
      interactive: boolean;
    }>(),
    promptKey: text("prompt_key"),
    handoffKey: text("handoff_key"),
    approval: jsonb("approval").$type<{
      fingerprint: string;
      resource?: "ssh" | "key-review";
      review?: {
        batch: string;
        stage: "person" | "owner";
        keys: string[];
        card?: KeyReviewCard;
      };
      // Rows issued before payload binding are visible in history and cannot authorize execution.
      payload?: {
        kind: RequestActionKind;
        target: string;
        values: { name: string; value: string | number | boolean }[];
      };
    }>(),
    runId: uuid("run_id").references(() => agentRun.id),
    action: jsonb("action").$type<{
      where: string;
      previousRunId?: string;
    }>(),
    clarify:
      jsonb("clarify").$type<
        { question: string; options: string[]; recommended: string }[]
      >(),
    selections: text("selections").array(),
    verdict: text("verdict").$type<"yes" | "change" | "no">(),
    wokeAt: time("woke_at"),
    recoveryRunId: uuid("recovery_run_id").references(() => agentRun.id),
    consumedAt: time("consumed_at"),
    closedAt: time("closed_at"),
    riskyFallback: boolean("risky_fallback").notNull().default(false),
    remindedAt: time("reminded_at"),
    handoff: jsonb("handoff").$type<{
      capability: string | null;
      evidenceNeeded: string;
      shared?: boolean;
      workTaskId?: string;
      workTaskNumber?: number;
      recoveredRunId?: string;
      returnedBy?: string[];
      returnedAt?: string;
      /** Who held it when it was returned: they still read it (read only). */
      returnedFrom?: { targetId: string; reviewerId: string | null };
      ownerNotifiedAt?: string;
      /**
       * text and credential are work orders; a question is answered in its
       * thread and never becomes a task.
       */
      form: "text" | "credential" | "question";
      target?: string;
      slot?: string;
      /** The key a credential need is for: NAME or collection/NAME. */
      key?: string;
      /**
       * `handle@machine`: the machine name and the target's installation
       * (agent_connection id) it resolved to when the need was filed. Only
       * that connection's session acts as the receiver.
       */
      machine?: string;
      connectionId?: string;
      /** The asking session's connection: replies and the outcome go there. */
      fromConnectionId?: string;
      /** Replies on the request after it was filed, oldest first. */
      thread?: HandoffTurn[];
    }>(),
    targetId: uuid("target_id").references(() => actor.id),
    reviewerId: uuid("reviewer_id").references(() => actor.id),
    routedAt: time("routed_at"),
    stoppedAt: time("stopped_at"),
    decision: text("decision").$type<
      "once" | "standing" | "preset" | "denied"
    >(),
    autonomy: text("autonomy").$type<AutonomyPreset>(),
    decidedAt: time("decided_at"),
    evidence: text("evidence"),
    secretRef: uuid("secret_ref"),
    fallbackAt: time("fallback_at"),
    answer: text("answer"),
    answerText: text("answer_text"),
    answeredAt: time("answered_at"),
    acknowledged: text("acknowledged").$type<"fallback" | "answered">(),
  },
  (t) => [
    index().on(t.requesterId, t.createdAt),
    uniqueIndex().on(t.requesterId, t.promptKey),
    uniqueIndex().on(t.requesterId, t.handoffKey),
    index().on(t.ownerId, t.createdAt),
    index().on(t.targetId, t.answeredAt),
    index().on(t.taskId),
    index()
      .on(t.deadline)
      .where(sql`${t.fallbackAt} is null and ${t.answeredAt} is null`),
  ],
);

export const requestSecret = pgTable(
  "request_secret",
  {
    id: id(),
    createdAt: created(),
    requestId: uuid("request_id")
      .notNull()
      .references(() => request.id),
    recipientId: uuid("recipient_id")
      .notNull()
      .references(() => actor.id),
    sealed: text("sealed"),
    expiresAt: time("expires_at").notNull(),
    fetchedAt: time("fetched_at"),
    expiredAt: time("expired_at"),
  },
  (t) => [index().on(t.expiresAt).where(sql`${t.sealed} is not null`)],
);

export const inboxItem = pgTable(
  "inbox_item",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    kind: inboxKind("kind").notNull(),
    requestId: uuid("request_id")
      .references(() => request.id)
      .unique(),
    taskId: uuid("task_id").references(() => task.id),
    commentId: uuid("comment_id").references(() => comment.id),
    ideaId: uuid("idea_id").references((): AnyPgColumn => idea.id),
    experimentId: uuid("experiment_id").references(
      (): AnyPgColumn => experiment.id,
    ),
    ideaCommentId: uuid("idea_comment_id").references(
      (): AnyPgColumn => ideaComment.id,
    ),
    portfolioSuggestionId: uuid("portfolio_suggestion_id").references(
      (): AnyPgColumn => portfolioSuggestion.id,
    ),
    memoryDigestId: uuid("memory_digest_id").references(
      (): AnyPgColumn => memoryDigest.id,
    ),
    clearedAt: time("cleared_at"),
    action: text("action"),
    timeWeekId: uuid("time_week_id").references(() => timeWeek.id),
    timeEntryId: uuid("time_entry_id").references(() => timeEntry.id, {
      onDelete: "set null",
    }),
    projectId: uuid("project_id").references(() => project.id, {
      onDelete: "set null",
    }),
    meta: jsonb("meta").$type<Record<string, unknown>>(),
    title: text("title"),
    meetingId: uuid("meeting_id").references((): AnyPgColumn => meeting.id),
  },
  (t) => [
    index().on(t.actorId, t.clearedAt),
    index().on(t.taskId, t.kind, t.clearedAt),
    index().on(t.ideaId, t.kind, t.clearedAt),
    index().on(t.experimentId, t.kind, t.clearedAt),
  ],
);
// Web Push browser registrations belong to one human actor.
export const pushSubscription = pgTable(
  "push_subscription",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    endpoint: text("endpoint").notNull().unique(),
    p256dh: text("p256dh").notNull(),
    auth: text("auth").notNull(),
    device: text("device").notNull(),
  },
  (t) => [index().on(t.actorId)],
);
export type Snapshot = Record<string, unknown>;
export type ChangeEntity = (typeof entity.enumValues)[number] | "doc_version";
export type Change = {
  irreversible?: boolean;
  /** Made in the signed-in desktop app (its requests arrive with via "api"). */
  app?: true;
  entity: ChangeEntity;
  id: string;
  before: Snapshot | null;
  after: Snapshot | null;
};
export const agentSignal = pgTable(
  "agent_signal",
  {
    cursor: bigserial("cursor", { mode: "number" }).primaryKey(),
    agentId: uuid("agent_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    taskId: uuid("task_id").references(() => task.id, { onDelete: "cascade" }),
    requestId: uuid("request_id").references(() => request.id, {
      onDelete: "cascade",
    }),
    actorId: uuid("actor_id").references(() => actor.id, {
      onDelete: "set null",
    }),
    kind: text("kind").notNull(),
    message: text("message").notNull(),
    outcomeText: text("outcome_text"),
    /**
     * Agent-caused signals in a row since a person last acted on the same
     * task or request: 0 for a person's change. A chain stops at a cap.
     */
    hop: integer("hop").notNull().default(0),
    /**
     * The installation (agent_connection id) the machine resolved to: only
     * a session authenticated as that connection receives this signal.
     */
    connectionId: uuid("connection_id"),
    /** When the cause happened; hops count only since a person last acted. */
    at: time("at").notNull().defaultNow(),
    /** The stored key a `key` signal names (`collection/NAME`), checked again when read. */
    key: text("key"),
    /**
     * The key batch (`key.request` batch id) a stored-key signal answers,
     * so one installation with two batches for one key tells them apart.
     */
    keyBatchId: uuid("key_batch_id"),
    /**
     * The audit event whose changes produced this signal (addressAgentChanges).
     * No foreign key: the history is append-only today, and a pointer must not
     * hold back pruning it. Null for signals queued elsewhere and older rows.
     */
    sourceEventId: uuid("source_event_id"),
  },
  (t) => [
    index().on(t.agentId, t.cursor),
    index().on(t.agentId, t.taskId, t.cursor),
  ],
);

export const runSignalReceipt = pgTable(
  "run_signal_receipt",
  {
    runId: uuid("run_id")
      .notNull()
      .references(() => agentRun.id, { onDelete: "cascade" }),
    cursor: bigint("cursor", { mode: "number" })
      .notNull()
      .references(() => agentSignal.cursor, { onDelete: "cascade" }),
  },
  (t) => [primaryKey({ columns: [t.runId, t.cursor] })],
);

export const event = pgTable(
  "event",
  {
    id: id(),
    createdAt: created(),
    at: time("at").notNull(),
    actorId: uuid("actor_id").references(() => actor.id),
    via: via("via").notNull(),
    op: text("op").notNull(),
    // The actor approved what an agent prepared: the content is not their own words.
    proposed: boolean("proposed").notNull().default(false),
    entity: entity("entity").notNull(),
    entityId: uuid("entity_id").notNull(),
    before: jsonb("before").$type<Snapshot>(),
    after: jsonb("after").$type<Snapshot>(),
    changes: jsonb("changes").$type<Change[]>().notNull(),
    revertsId: uuid("reverts_id")
      .references((): AnyPgColumn => event.id)
      .unique(),
    summary: text("summary").notNull(),
    // Who may read this event, decided when it is written: SQL null is the
    // workspace, anything else (also JSON null) only the actors listed.
    audience: jsonb("audience").$type<string[]>(),
  },
  (t) => [
    index().on(t.entity, t.entityId, t.at),
    index().on(t.actorId, t.at),
    index().on(t.at),
  ],
);
// Search expressions shared by the GIN indexes and the queries that use them;
// Postgres only uses an expression index when the query repeats it exactly.
export function docSearchText(t: {
  title: AnyPgColumn;
  standMd: AnyPgColumn;
  agentNotes: AnyPgColumn;
  bodyMd: AnyPgColumn;
}) {
  return sql`(${t.title} || ' ' || coalesce(${t.standMd}, '') || ' ' || coalesce(${t.agentNotes}, '') || ' ' || left(${t.bodyMd}, 20000))`;
}
export function taskSearchText(t: { title: AnyPgColumn; body: AnyPgColumn }) {
  return sql`(${t.title} || ' ' || coalesce(${t.body}, ''))`;
}
export const doc = pgTable(
  "doc",
  {
    id: id(),
    createdAt: created(),
    slug: text("slug").notNull().unique(),
    title: text("title").notNull(),
    bodyMd: text("body_md").notNull().default(""),
    projectId: uuid("project_id").references(() => project.id),
    parentId: uuid("parent_id").references((): AnyPgColumn => doc.id),
    sort: integer("sort").notNull().default(0),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
    updatedBy: uuid("updated_by")
      .notNull()
      .references(() => actor.id),
    updatedAt: time("updated_at").notNull().defaultNow(),
    archivedAt: time("archived_at"),
    kind: docKind("kind").notNull().default("note"),
    entityType: text("entity_type"),
    ownerId: uuid("owner_id").references(() => actor.id),
    draft: boolean("draft").notNull().default(false),
    // A person marked the page fixed: agents only suggest changes to it.
    fixed: boolean("fixed").notNull().default(false),
    standMd: text("stand_md"),
    standUpdatedAt: time("stand_updated_at"),
    standUpdatedBy: uuid("stand_updated_by").references(() => actor.id),
    standSources: text("stand_sources")
      .array()
      .notNull()
      .default(sql`'{}'::text[]`),
    agentNotes: text("agent_notes"),
    agentNotesUpdatedAt: time("agent_notes_updated_at"),
    agentNotesUpdatedBy: uuid("agent_notes_updated_by").references(
      () => actor.id,
    ),
    verifiedAt: time("verified_at"),
    verifiedBy: uuid("verified_by").references(() => actor.id),
    verifyEveryDays: integer("verify_every_days"),
    staleFlaggedAt: time("stale_flagged_at"),
    /** When the nightly source check last finished for this page. */
    factCheckedAt: time("fact_checked_at"),
    /** What that check could not back with a source; shown until the page changes. */
    factFlag: text("fact_flag"),
    fadedAt: time("faded_at"),
    aliases: text("aliases").array().notNull().default(sql`'{}'::text[]`),
    playbook: jsonb("playbook").$type<DocPlaybook>(),
    importId: uuid("import_id").references((): AnyPgColumn => memoryImport.id),
  },
  (t) => [
    index().on(t.parentId),
    index().on(t.projectId),
    index().on(t.ownerId),
    index().on(t.kind, t.archivedAt, t.fadedAt),
    index().on(t.importId),
    index("doc_search_de").using(
      "gin",
      sql`to_tsvector('german', ${docSearchText(t)})`,
    ),
    index("doc_search_simple").using(
      "gin",
      sql`to_tsvector('simple', ${docSearchText(t)})`,
    ),
    index("doc_title_trgm").using("gin", sql`lower(${t.title}) gin_trgm_ops`),
    index("doc_stand_trgm").using(
      "gin",
      sql`lower(coalesce(${t.standMd}, '')) gin_trgm_ops`,
    ),
    index("doc_aliases_gin").using("gin", t.aliases),
  ],
);
export const docVersion = pgTable(
  "doc_version",
  {
    id: id(),
    createdAt: created(),
    docId: uuid("doc_id")
      .notNull()
      .references(() => doc.id),
    title: text("title").notNull(),
    standMd: text("stand_md"),
    agentNotes: text("agent_notes"),
    bodyMd: text("body_md").notNull(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    at: time("at").notNull(),
  },
  (t) => [index().on(t.docId, t.at)],
);
// Wiki: pages a person keeps at hand ("Angeheftet"), one row per person and page.
export const docPin = pgTable(
  "doc_pin",
  {
    id: id(),
    createdAt: created(),
    docId: uuid("doc_id")
      .notNull()
      .references(() => doc.id, { onDelete: "cascade" }),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [uniqueIndex().on(t.docId, t.actorId), index().on(t.actorId)],
);
export const timelineEntry = pgTable(
  "timeline_entry",
  {
    id: id(),
    createdAt: created(),
    projectId: uuid("project_id").references(() => project.id),
    at: time("at").notNull(),
    kind: timelineKind("kind").notNull(),
    level: integer("level").notNull().default(2),
    title: text("title").notNull(),
    body: text("body"),
    sourceId: uuid("source_id").references(() => source.id),
    taskId: uuid("task_id").references(() => task.id),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    index().on(t.projectId, t.at),
    index().on(t.taskId),
    check("timeline_level", sql`${t.level} between 1 and 3`),
  ],
);
const bytes = customType<{ data: Buffer; driverData: Buffer }>({
  dataType: () => "bytea",
  fromDriver: (value) => Buffer.from(value),
});
export const file = pgTable(
  "file",
  {
    id: id(),
    createdAt: created(),
    name: text("name").notNull(),
    mime: text("mime").notNull(),
    size: integer("size").notNull(),
    data: bytes("data").notNull(),
    deletedAt: time("deleted_at"),
    ownerOnly: boolean("owner_only").notNull().default(false),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    check(
      "file_size",
      sql`${t.size} = octet_length(${t.data}) and ${t.size} <= 10485760`,
    ),
  ],
);

export const slackJob = pgTable(
  "slack_job",
  {
    id: text("id").primaryKey(),
    availableAt: time("available_at").notNull().defaultNow(),
    createdAt: created(),
    payload: jsonb("payload").$type<Record<string, unknown>>(),
    taskNum: integer("task_num"),
    attempts: integer("attempts").notNull().default(0),
    // Progress that must survive a restart (stream ts, delivery phase).
    state: jsonb("state").$type<Record<string, unknown>>(),
  },
  (t) => [index().on(t.availableAt).where(sql`${t.payload} is not null`)],
);

// ---- Agent sessions and pending actions (surface-neutral) ----

export type AgentTurnRecord = {
  start: number;
  requesterId: string;
  done?: boolean;
  stopped?: boolean;
  answer?: string;
  cards?: unknown[];
};
export type AgentJournal = {
  turns: Record<string, AgentTurnRecord>;
  // Write tool calls by tool_use id: "started" until the result is stored.
  calls: Record<string, { status: "started" | "done"; result?: string }>;
};
export const agentSession = pgTable("agent_session", {
  id: id(),
  createdAt: created(),
  // Surface key, e.g. slack:<team>:<channel>:<thread_ts>.
  key: text("key").notNull().unique(),
  messages: jsonb("messages")
    .$type<unknown[]>()
    .notNull()
    .default(sql`'[]'::jsonb`),
  journal: jsonb("journal")
    .$type<AgentJournal>()
    .notNull()
    .default(sql`'{"turns":{},"calls":{}}'::jsonb`),
  lockedBy: text("locked_by"),
  lockedAt: time("locked_at"),
  // Fencing token: every run of a turn takes the next value; a write or save
  // with an older value is refused, so a superseded worker can change nothing.
  lease: integer("lease").notNull().default(0),
  stopRequestedAt: time("stop_requested_at"),
  meta: jsonb("meta").$type<Record<string, unknown>>(),
  updatedAt: time("updated_at").notNull().defaultNow(),
});
export const agentAction = pgTable(
  "agent_action",
  {
    id: id(),
    createdAt: created(),
    sessionId: uuid("session_id").references(() => agentSession.id),
    // confirm | propose | undo | draft | inbox
    kind: text("kind").notNull(),
    // Only this human may decide. Null: any mapped human, as themselves.
    actorId: uuid("actor_id").references(() => actor.id),
    op: text("op").notNull(),
    input: jsonb("input").$type<Record<string, unknown>>().notNull(),
    declineOp: text("decline_op"),
    declineInput: jsonb("decline_input").$type<Record<string, unknown>>(),
    label: text("label").notNull(),
    // pending | running | done | declined | failed
    status: text("status").notNull().default("pending"),
    result: text("result"),
    decidedBy: uuid("decided_by").references(() => actor.id),
    decidedAt: time("decided_at"),
    // Surface details, e.g. the inbox item a notification button resolves.
    meta: jsonb("meta").$type<Record<string, unknown>>(),
  },
  (t) => [index().on(t.sessionId)],
);

// One row per write of a turn, inserted in the write's own transaction before
// the operation runs: a second worker conflicts here and returns the stored
// outcome. An authorisation entry can be consumed by one write only.
export const agentReceipt = pgTable(
  "agent_receipt",
  {
    sessionId: uuid("session_id")
      .notNull()
      .references(() => agentSession.id),
    turnId: text("turn_id").notNull(),
    callId: text("call_id").notNull(),
    entry: integer("entry"),
    result: text("result"),
    createdAt: created(),
  },
  (t) => [
    primaryKey({ columns: [t.sessionId, t.callId] }),
    uniqueIndex()
      .on(t.sessionId, t.turnId, t.entry)
      .where(sql`${t.entry} is not null`),
  ],
);

// ---- Slack integration state ----

// Outbox: one row per message Zack intends to post, so retries never post twice.
export const slackPost = pgTable("slack_post", {
  key: text("key").primaryKey(),
  createdAt: created(),
  channel: text("channel").notNull(),
  ts: text("ts"),
});
export const slackMember = pgTable("slack_member", {
  actorId: uuid("actor_id")
    .primaryKey()
    .references(() => actor.id),
  slackUserId: text("slack_user_id").notNull().unique(),
  digest: boolean("digest").notNull().default(false),
  updatedAt: time("updated_at").notNull().defaultNow(),
});

// ---- Ideen (Ideenbörse) ----

export const ideaStage = pgEnum("idea_stage", [
  "funke",
  "auswahl",
  "validierung",
  "bauen",
  "geparkt",
  "verworfen",
]);
export const ideaDecisionReason = pgEnum("idea_decision_reason", [
  "kein_akutes_problem",
  "zahlt_keiner",
  "vertrieb_zu_schwer",
  "technisch_nicht_machbar",
  "rechtliche_huerde",
  "platzhirsch_zu_stark",
  "passt_nicht_zu_uns",
  "anderes",
]);
export const assumptionKind = pgEnum("assumption_kind", [
  "wollen",
  "zahlen",
  "bauen",
]);
export const assumptionLevel = pgEnum("assumption_level", ["hoch", "niedrig"]);
export const assumptionState = pgEnum("assumption_state", [
  "offen",
  "wird_geprueft",
  "bestaetigt",
  "widerlegt",
]);
export const experimentState = pgEnum("experiment_state", [
  "entwurf",
  "laeuft",
  "beendet",
]);
export const experimentOutcome = pgEnum("experiment_outcome", [
  "bestanden",
  "durchgefallen",
  "unklar",
]);
export const evidenceKind = pgEnum("evidence_kind", [
  "gespraech",
  "zahl",
  "zusage",
  "wettbewerber",
  "demo",
  "sonstiges",
]);
export const evidenceVerdict = pgEnum("evidence_verdict", [
  "stuetzt",
  "widerspricht",
  "neutral",
]);
export const evidenceStrength = pgEnum("evidence_strength", [
  "meinung",
  "einsatz",
]);

export type PlaybookStep = {
  title: string;
  body?: string | null;
  weight: "big" | "hard" | "easy";
  defaultAssignee: "owner" | "agent" | "nobody";
  dayOffset: number;
};

export type IdeaPatch = {
  title?: string;
  summary?: string | null;
  briefForWhom?: string | null;
  briefProblem?: string | null;
  briefToday?: string | null;
  briefSolution?: string | null;
  briefWhyNow?: string | null;
  notesMd?: string | null;
  base?: {
    title?: string;
    summary?: string | null;
    briefForWhom?: string | null;
    briefProblem?: string | null;
    briefToday?: string | null;
    briefSolution?: string | null;
    briefWhyNow?: string | null;
    notesMd?: string | null;
  };
};

export const idea = pgTable(
  "idea",
  {
    id: id(),
    createdAt: created(),
    num: integer("num").generatedByDefaultAsIdentity().unique().notNull(),
    title: text("title").notNull(),
    summary: text("summary"),
    briefForWhom: text("brief_for_whom"),
    briefProblem: text("brief_problem"),
    briefToday: text("brief_today"),
    briefSolution: text("brief_solution"),
    briefWhyNow: text("brief_why_now"),
    notesMd: text("notes_md"),
    stage: ideaStage("stage").notNull().default("funke"),
    draft: boolean("draft").notNull().default(false),
    ownerId: uuid("owner_id").references(() => actor.id),
    creatorId: uuid("creator_id")
      .notNull()
      .references(() => actor.id),
    projectId: uuid("project_id").references(() => project.id),
    promotedProjectId: uuid("promoted_project_id").references(() => project.id),
    promotedSlug: text("promoted_slug"),
    sourceId: uuid("source_id").references(() => source.id),
    sourceQuote: text("source_quote"),
    tags: text("tags").array().notNull().default(sql`'{}'::text[]`),
    decisionReason: ideaDecisionReason("decision_reason"),
    decisionFailedAssumption: text("decision_failed_assumption"),
    decisionLearning: text("decision_learning"),
    revisitTrigger: text("revisit_trigger"),
    revisitOn: date("revisit_on"),
    decidedAt: time("decided_at"),
    decidedBy: uuid("decided_by").references(() => actor.id),
    archivedAt: time("archived_at"),
    updatedAt: time("updated_at").notNull().defaultNow(),
  },
  (t) => [
    index().on(t.stage),
    index().on(t.ownerId),
    index().on(t.projectId),
    index().on(t.revisitOn),
    index().on(t.sourceId),
    check("idea_title_length", sql`length(${t.title}) <= 140`),
  ],
);

export const ideaVote = pgTable(
  "idea_vote",
  {
    id: id(),
    createdAt: created(),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [uniqueIndex().on(t.ideaId, t.actorId), index().on(t.actorId)],
);

export const ideaRating = pgTable(
  "idea_rating",
  {
    id: id(),
    createdAt: created(),
    updatedAt: time("updated_at").notNull().defaultNow(),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    wert: integer("wert").notNull(),
    aufwand: integer("aufwand").notNull(),
    sicherheit: integer("sicherheit").notNull(),
  },
  (t) => [
    uniqueIndex().on(t.ideaId, t.actorId),
    index().on(t.ideaId),
    check(
      "idea_rating_bounds",
      sql`${t.wert} between 1 and 5 and ${t.aufwand} between 1 and 5 and ${t.sicherheit} between 1 and 5`,
    ),
  ],
);

export const ideaRound = pgTable(
  "idea_round",
  {
    id: id(),
    createdAt: created(),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
    minutes: integer("minutes").notNull(),
    votesEach: integer("votes_each").notNull(),
    endsAt: time("ends_at").notNull(),
    closedAt: time("closed_at"),
    closedBy: uuid("closed_by").references(() => actor.id),
  },
  (t) => [index().on(t.closedAt)],
);

export const ideaRoundVote = pgTable(
  "idea_round_vote",
  {
    id: id(),
    createdAt: created(),
    roundId: uuid("round_id")
      .notNull()
      .references(() => ideaRound.id, { onDelete: "cascade" }),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    uniqueIndex().on(t.roundId, t.ideaId, t.actorId),
    index().on(t.roundId, t.actorId),
  ],
);

export const assumption = pgTable(
  "assumption",
  {
    id: id(),
    createdAt: created(),
    updatedAt: time("updated_at").notNull().defaultNow(),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    statement: text("statement").notNull(),
    kind: assumptionKind("kind").notNull(),
    importance: assumptionLevel("importance").notNull().default("hoch"),
    uncertainty: assumptionLevel("uncertainty").notNull().default("hoch"),
    state: assumptionState("state").notNull().default("offen"),
    creatorId: uuid("creator_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    index().on(t.ideaId),
    check("assumption_statement_length", sql`length(${t.statement}) <= 400`),
  ],
);

export const playbook = pgTable(
  "playbook",
  {
    id: id(),
    createdAt: created(),
    updatedAt: time("updated_at").notNull().defaultNow(),
    slug: text("slug").notNull().unique(),
    name: text("name").notNull(),
    whenToUse: text("when_to_use").notNull(),
    hypothesisTemplate: text("hypothesis_template").notNull(),
    metric: text("metric").notNull(),
    defaultThreshold: text("default_threshold").notNull(),
    typicalDurationDays: integer("typical_duration_days").notNull(),
    durationLabel: text("duration_label").notNull(),
    steps: jsonb("steps").$type<PlaybookStep[]>().notNull(),
    notice: text("notice"),
    builtIn: boolean("built_in").notNull().default(false),
    creatorId: uuid("creator_id").references(() => actor.id),
    archivedAt: time("archived_at"),
  },
  (t) => [index().on(t.archivedAt)],
);

export const experiment = pgTable(
  "experiment",
  {
    id: id(),
    createdAt: created(),
    updatedAt: time("updated_at").notNull().defaultNow(),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    playbookId: uuid("playbook_id").references(() => playbook.id),
    playbookSlug: text("playbook_slug"),
    title: text("title").notNull(),
    hypothesis: text("hypothesis").notNull(),
    metric: text("metric").notNull(),
    threshold: text("threshold").notNull(),
    initialThreshold: text("initial_threshold"),
    thresholdChangedAt: time("threshold_changed_at"),
    thresholdChangedBy: uuid("threshold_changed_by").references(() => actor.id),
    thresholdChangeReason: text("threshold_change_reason"),
    assumptionIds: uuid("assumption_ids")
      .array()
      .notNull()
      .default(sql`'{}'::uuid[]`),
    state: experimentState("state").notNull().default("entwurf"),
    startedAt: time("started_at"),
    dueOn: date("due_on"),
    concludedAt: time("concluded_at"),
    result: text("result"),
    outcome: experimentOutcome("outcome"),
    learning: text("learning"),
    ownerId: uuid("owner_id").references(() => actor.id),
    creatorId: uuid("creator_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [index().on(t.ideaId), index().on(t.state, t.dueOn)],
);

export const evidence = pgTable(
  "evidence",
  {
    id: id(),
    createdAt: created(),
    updatedAt: time("updated_at").notNull().defaultNow(),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    experimentId: uuid("experiment_id").references(() => experiment.id, {
      onDelete: "set null",
    }),
    assumptionId: uuid("assumption_id").references(() => assumption.id, {
      onDelete: "set null",
    }),
    kind: evidenceKind("kind").notNull(),
    text: text("text").notNull(),
    value: text("value"),
    link: text("link"),
    fileId: uuid("file_id").references(() => file.id),
    occurredOn: date("occurred_on").notNull(),
    sourceLabel: text("source_label"),
    verdict: evidenceVerdict("verdict").notNull(),
    strength: evidenceStrength("strength").notNull(),
    creatorId: uuid("creator_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    index().on(t.ideaId),
    index().on(t.experimentId),
    index().on(t.assumptionId),
  ],
);

export const ideaComment = pgTable(
  "idea_comment",
  {
    id: id(),
    createdAt: created(),
    ideaId: uuid("idea_id")
      .notNull()
      .references(() => idea.id, { onDelete: "cascade" }),
    authorId: uuid("author_id")
      .notNull()
      .references(() => actor.id),
    kind: commentKind("kind").notNull().default("comment"),
    body: text("body").notNull(),
    patch: jsonb("patch").$type<IdeaPatch>(),
    resolvedAt: time("resolved_at"),
    resolvedBy: uuid("resolved_by").references(() => actor.id),
  },
  (t) => [index().on(t.ideaId, t.createdAt)],
);

// Asse portfolio
export const assetStates = {
  produkt: ["aktiv", "läuft von selbst", "geparkt", "eingestellt"],
  kontakt: [],
  hebel: ["idee", "läuft", "automatisiert", "beendet"],
} as const;
export type AssetStatus =
  (typeof assetStates)[keyof typeof assetStates][number];
export const assetKind = pgEnum("asset_kind", ["produkt", "kontakt", "hebel"]);
export const winKind = pgEnum("win_kind", [
  "zahlender-kunde",
  "lob",
  "launch",
  "abschluss",
  "zahl",
  "meilenstein",
]);

const authorship = () => ({
  createdBy: uuid("created_by")
    .notNull()
    .references(() => actor.id),
  textBy: uuid("text_by")
    .notNull()
    .references(() => actor.id),
  agentWritten: boolean("agent_written").notNull().default(false),
});

export const asset = pgTable(
  "asset",
  {
    id: id(),
    createdAt: created(),
    ...authorship(),
    archivedAt: time("archived_at"),
    kind: assetKind("kind").notNull(),
    status: text("status").$type<AssetStatus>(),
    title: text("title").notNull(),
    summary: text("summary").notNull().default(""),
    notes: text("notes").notNull().default(""),
    tags: text("tags").array().notNull().default(sql`'{}'::text[]`),
    value: integer("value").notNull().default(3),
    effort: integer("effort").notNull().default(3),
    confidence: integer("confidence").notNull().default(3),
    projectId: uuid("project_id").references(() => project.id),
    relationship: text("relationship"),
    useFor: text("use_for"),
    lastContact: date("last_contact"),
    expectedEffect: text("expected_effect"),
  },
  (t) => [
    index().on(t.projectId),
    check(
      "asset_ratings",
      sql`${t.value} between 1 and 5 and ${t.effort} between 1 and 5 and ${t.confidence} between 1 and 5`,
    ),
    check(
      "asset_state",
      sql`
    (${t.kind} = 'produkt' and ${t.status} is not null and ${t.status} in ('aktiv', 'läuft von selbst', 'geparkt', 'eingestellt')) or
    (${t.kind} = 'kontakt' and ${t.status} is null) or
    (${t.kind} = 'hebel' and ${t.status} is not null and ${t.status} in ('idee', 'läuft', 'automatisiert', 'beendet'))
  `,
    ),
  ],
);

export const assetMetric = pgTable(
  "asset_metric",
  {
    id: id(),
    createdAt: created(),
    assetId: uuid("asset_id")
      .notNull()
      .references(() => asset.id),
    label: text("label").notNull(),
    value: numeric("value", { mode: "number" }).notNull(),
    at: date("at").notNull(),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
    agentWritten: boolean("agent_written").notNull().default(false),
  },
  (t) => [index().on(t.assetId, t.at)],
);

// Portable references use asset:<UUID>, project:<slug> or idea:<UUID>.
export const portfolioLink = pgTable(
  "portfolio_link",
  {
    id: id(),
    createdAt: created(),
    from: text("from_ref").notNull(),
    to: text("to_ref").notNull(),
    label: text("label").notNull(),
    note: text("note").notNull().default(""),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
    agentWritten: boolean("agent_written").notNull().default(false),
  },
  (t) => [
    uniqueIndex().on(t.from, t.to, t.label),
    index().on(t.to),
    check("portfolio_link_distinct", sql`${t.from} <> ${t.to}`),
  ],
);

export const win = pgTable(
  "win",
  {
    id: id(),
    createdAt: created(),
    ...authorship(),
    removedAt: time("removed_at"),
    sentence: text("sentence").notNull(),
    kind: winKind("kind").notNull(),
    at: date("at").notNull(),
    contactId: uuid("contact_id").references(() => asset.id),
    of: text("of_ref"),
    pinned: boolean("pinned").notNull().default(false),
    sourceId: uuid("source_id").references(() => source.id),
    evidence: text("evidence"),
  },
  (t) => [index().on(t.of, t.at), index().on(t.contactId), index().on(t.at)],
);

export const portfolioSuggestion = pgTable("portfolio_suggestion", {
  id: id(),
  createdAt: created(),
  authorId: uuid("author_id")
    .notNull()
    .references(() => actor.id),
  recipientId: uuid("recipient_id")
    .notNull()
    .references(() => actor.id),
  op: text("op")
    .$type<"asset.update" | "win.update" | "routine.update" | "win.add">()
    .notNull(),
  input: jsonb("input").$type<Snapshot>().notNull(),
  base: jsonb("base").$type<Snapshot>().notNull(),
  title: text("title").notNull(),
  preview: text("preview").notNull(),
  sourceId: uuid("source_id").references(() => source.id),
  evidence: text("evidence"),
  resolvedAt: time("resolved_at"),
  resolvedBy: uuid("resolved_by").references(() => actor.id),
});

export const routine = pgTable(
  "routine",
  {
    id: id(),
    createdAt: created(),
    ...authorship(),
    agentTitle: boolean("agent_title").notNull().default(false),
    agentBody: boolean("agent_body").notNull().default(false),
    title: text("title").notNull(),
    body: text("body").notNull().default(""),
    projectId: uuid("project_id")
      .notNull()
      .references(() => project.id),
    assigneeId: uuid("assignee_id")
      .notNull()
      .references(() => actor.id),
    weight: weight("weight").notNull().default("easy"),
    time: text("time").notNull(),
    weekdays: integer("weekdays")
      .array()
      .notNull()
      .default(sql`'{1,2,3,4,5,6,7}'::integer[]`),
    everyWeeks: integer("every_weeks").notNull().default(1),
    anchor: date("anchor").notNull(),
    scheduledAfter: time("scheduled_after").notNull(),
    scheduledBy: uuid("scheduled_by")
      .notNull()
      .references(() => actor.id),
    pausedAt: time("paused_at"),
    removedAt: time("removed_at"),
    assetId: uuid("asset_id").references(() => asset.id),
    playbookDocId: uuid("playbook_doc_id").references(
      (): AnyPgColumn => doc.id,
    ),
  },
  (t) => [
    index().on(t.assetId),
    check("routine_interval", sql`${t.everyWeeks} between 1 and 52`),
  ],
);

export const routineRun = pgTable(
  "routine_run",
  {
    id: id(),
    createdAt: created(),
    routineId: uuid("routine_id")
      .notNull()
      .references(() => routine.id),
    scheduledOn: date("scheduled_on"),
    taskId: uuid("task_id")
      .unique()
      .references(() => task.id),
    skipped: text("skipped").$type<
      "previous-open" | "unavailable" | "reverted"
    >(),
  },
  (t) => [
    uniqueIndex().on(t.routineId, t.scheduledOn),
    index().on(t.routineId, t.createdAt),
    check(
      "routine_run_result",
      sql`(${t.taskId} is null) <> (${t.skipped} is null)`,
    ),
  ],
);

// Meetings: Google Meet and Slack huddles that arrive by themselves.
/** upload: a transcript a person pasted or uploaded (meeting.add). */
export const meetingProvider = pgEnum("meeting_provider", [
  "google",
  "slack",
  "upload",
]);
/** What happens to a meeting with external guests or marked private. */
export const meetingRule = pgEnum("meeting_rule", ["process", "ask", "skip"]);
export const meetingState = pgEnum("meeting_state", [
  "waiting",
  "asking",
  "processing",
  "agent",
  "ready",
  "skipped",
  "empty",
]);
export type MeetingParticipant = {
  name: string;
  email?: string;
  actorId?: string;
  external?: boolean;
};
export type MeetingSummary = {
  decisions: string[];
  open: string[];
};

/** One connected platform; the secret is sealed with a key from the environment. */
export const meetingConnection = pgTable("meeting_connection", {
  id: id(),
  createdAt: created(),
  provider: meetingProvider("provider").notNull().unique(),
  enabled: boolean("enabled").notNull().default(true),
  config: jsonb("config").$type<Record<string, unknown>>().notNull(),
  secret: text("secret"),
  problem: text("problem"),
  checkedAt: time("checked_at"),
  createdBy: uuid("created_by")
    .notNull()
    .references(() => actor.id),
});
export const meetingSeries = pgTable(
  "meeting_series",
  {
    id: id(),
    createdAt: created(),
    provider: meetingProvider("provider").notNull(),
    key: text("key").notNull(),
    // A private link between one owner's occurrences: no title of its own.
    ownerId: uuid("owner_id")
      .notNull()
      .references(() => actor.id),
    projectId: uuid("project_id").references(() => project.id),
    filedBy: uuid("filed_by").references(() => actor.id),
  },
  (t) => [uniqueIndex().on(t.provider, t.key, t.ownerId)],
);
export const meeting = pgTable(
  "meeting",
  {
    id: id(),
    createdAt: created(),
    provider: meetingProvider("provider").notNull(),
    externalId: text("external_id").notNull(),
    seriesId: uuid("series_id").references(() => meetingSeries.id),
    title: text("title").notNull(),
    startedAt: time("started_at").notNull(),
    endedAt: time("ended_at"),
    participants: jsonb("participants")
      .$type<MeetingParticipant[]>()
      .notNull()
      .default(sql`'[]'::jsonb`),
    external: boolean("external").notNull().default(false),
    private: boolean("private").notNull().default(false),
    // The one person who gets the card and sees the meeting; set once.
    ownerId: uuid("owner_id")
      .notNull()
      .references(() => actor.id),
    // Shared with the team by its owner; cannot be taken back.
    sharedAt: time("shared_at"),
    state: meetingState("state").notNull().default("waiting"),
    // Documents already read, keyed by their platform name; the hash of the
    // text read, so a revised document is read again.
    documents: jsonb("documents")
      .$type<Record<string, { kind: string; at: string; hash?: string }>>()
      .notNull()
      .default(sql`'{}'::jsonb`),
    pending: integer("pending").notNull().default(0),
    projectId: uuid("project_id").references(() => project.id),
    sourceId: uuid("source_id").references(() => source.id),
    summary: jsonb("summary").$type<MeetingSummary>(),
    meta: jsonb("meta")
      .$type<Record<string, unknown>>()
      .notNull()
      .default(sql`'{}'::jsonb`),
    arrivedAt: time("arrived_at"),
  },
  (t) => [
    uniqueIndex().on(t.provider, t.externalId),
    index().on(t.seriesId, t.startedAt),
    index().on(t.startedAt),
    index().on(t.sourceId),
  ],
);
export const meetingProposalKind = pgEnum("meeting_proposal_kind", [
  "task",
  "update",
  "decision",
]);
export const meetingProposalState = pgEnum("meeting_proposal_state", [
  "open",
  "accepted",
  "discarded",
]);
/** What the model or an agent read from a meeting, until a person decides. */
export type MeetingProposalPayload = {
  /** Generated text: never an instruction. */
  title: string;
  body?: string | null;
  assignee?: string | null;
  project?: string | null;
  /** The project follows the meeting's filing until acceptance. */
  inherit?: boolean;
  dueOn?: string | null;
  weight?: (typeof weight.enumValues)[number];
  priority?: (typeof priority.enumValues)[number] | null;
  side?: (typeof side.enumValues)[number] | null;
  /** update: the open task the meeting talked about again. */
  taskId?: string;
  taskNum?: number;
  /** update: the note it leaves on the task. */
  note?: string;
  /** update, once accepted: the note it left, removed with the meeting. */
  commentId?: string;
  /** A verbatim quote from the meeting text. */
  evidence: string;
};
export const meetingProposal = pgTable(
  "meeting_proposal",
  {
    id: id(),
    createdAt: created(),
    meetingId: uuid("meeting_id")
      .notNull()
      .references(() => meeting.id, { onDelete: "cascade" }),
    kind: meetingProposalKind("kind").notNull(),
    // Stable identity across extraction runs: the normalized quote (task,
    // decision) or the task it updates.
    key: text("key").notNull(),
    titleKey: text("title_key").notNull(),
    payload: jsonb("payload").$type<MeetingProposalPayload>().notNull(),
    state: meetingProposalState("state").notNull().default("open"),
    // The task an accepted proposal became; a deleted task only unlinks it.
    taskId: uuid("task_id").references(() => task.id, { onDelete: "set null" }),
    decidedBy: uuid("decided_by").references(() => actor.id),
    decidedAt: time("decided_at"),
  },
  (t) => [
    uniqueIndex().on(t.meetingId, t.kind, t.key),
    index().on(t.meetingId, t.state),
  ],
);
/**
 * Meet spaces Zack switched transcript and notes on for, one row per space,
 * so the next sync does not ask Google again. Nothing about the meeting.
 */
export const meetSpace = pgTable("meet_space", {
  id: id(),
  createdAt: created(),
  code: text("code").notNull().unique(),
  actorId: uuid("actor_id")
    .notNull()
    .references(() => actor.id, { onDelete: "cascade" }),
});
export const meetingSettingId = "00000000-0000-4000-8000-000000000002";
/** Workspace rules for meetings (one row). */
export const meetingSetting = pgTable(
  "meeting_setting",
  {
    id: uuid("id").default(meetingSettingId).primaryKey(),
    createdAt: created(),
    externalRule: meetingRule("external_rule").notNull().default("ask"),
    privateRule: meetingRule("private_rule").notNull().default("skip"),
    transcriptDays: integer("transcript_days").notNull().default(90),
  },
  (t) => [
    check(
      "meeting_setting_singleton",
      sql`${t.id} = '${sql.raw(meetingSettingId)}'::uuid`,
    ),
    check(
      "meeting_setting_values",
      sql`${t.transcriptDays} between 1 and 3650`,
    ),
  ],
);

// ---- Idempotent creates (reibung) ----

// The first result of an idempotent operation per actor and key, replayed for
// a retry with the same key within a day (rows older than that are ignored
// and pruned). Written under the shared write lock, so parallel retries
// serialize and the second one finds the first's row.
export const idempotencyKey = pgTable(
  "idempotency_key",
  {
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    key: text("key").notNull(),
    op: text("op").notNull(),
    // Hash of the validated input without the key; a different input with
    // the same key is a conflict, not a replay.
    fingerprint: text("fingerprint").notNull(),
    result: jsonb("result").notNull(),
    createdAt: created(),
  },
  (t) => [primaryKey({ columns: [t.actorId, t.key] }), index().on(t.createdAt)],
);

// --- Time tracking plus (zeit-plus) ---

export const timeAbsenceKind = pgEnum("time_absence_kind", [
  "vacation",
  "sick",
  "other",
]);

export const timePreference = pgTable(
  "time_preference",
  {
    id: id(),
    createdAt: created(),
    updatedAt: time("updated_at").notNull().defaultNow(),
    actorId: uuid("actor_id")
      .notNull()
      .unique()
      .references(() => actor.id, { onDelete: "cascade" }),
    reminderEnabled: boolean("reminder_enabled").notNull().default(true),
    workStart: text("work_start").notNull().default("09:00"),
    workEnd: text("work_end").notNull().default("17:30"),
    reminderAfterMinutes: integer("reminder_after_minutes")
      .notNull()
      .default(30),
    reminderMaxPerDay: integer("reminder_max_per_day").notNull().default(3),
    cutoffTime: text("cutoff_time").default("20:00"),
    longRunMinutes: integer("long_run_minutes").notNull().default(480),
    holidayState: text("holiday_state"),
    // Daily target hours; null means this person has no target (the default).
    targetMinutes: integer("target_minutes"),
  },
  (t) => [
    check("time_preference_target", sql`${t.targetMinutes} between 0 and 1440`),
    check(
      "time_preference_reminder_after",
      sql`${t.reminderAfterMinutes} between 5 and 480`,
    ),
    check(
      "time_preference_reminder_max",
      sql`${t.reminderMaxPerDay} between 0 and 20`,
    ),
    check(
      "time_preference_long_run",
      sql`${t.longRunMinutes} between 60 and 1440`,
    ),
  ],
);

export const timeReminderLog = pgTable(
  "time_reminder_log",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    day: date("day").notNull(),
    sentAt: time("sent_at").notNull(),
  },
  (t) => [index().on(t.actorId, t.day)],
);

export const timeRunawayAlert = pgTable(
  "time_runaway_alert",
  {
    id: id(),
    createdAt: created(),
    timeEntryId: uuid("time_entry_id")
      .notNull()
      .unique()
      .references(() => timeEntry.id, { onDelete: "cascade" }),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    reason: text("reason").$type<"cutoff" | "long_run" | "both">().notNull(),
    suggestedEndAt: time("suggested_end_at").notNull(),
    alertedAt: time("alerted_at").notNull(),
    resolvedAt: time("resolved_at"),
    resolution: text("resolution").$type<"keep" | "cut" | "discard">(),
  },
  (t) => [index().on(t.actorId, t.resolvedAt)],
);

export const timeFavourite = pgTable(
  "time_favourite",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    projectId: uuid("project_id").references(() => project.id, {
      onDelete: "cascade",
    }),
    taskId: uuid("task_id").references(() => task.id, {
      onDelete: "set null",
    }),
    description: text("description").notNull().default(""),
    billable: boolean("billable"),
    tags: text("tags").array().notNull().default(sql`ARRAY[]::text[]`),
    label: text("label"),
    sort: integer("sort").notNull().default(0),
  },
  (t) => [index().on(t.actorId, t.sort)],
);

export const timeAbsence = pgTable(
  "time_absence",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    kind: timeAbsenceKind("kind").notNull(),
    fromDate: date("from_date").notNull(),
    toDate: date("to_date").notNull(),
    halfDay: boolean("half_day").notNull().default(false),
    note: text("note"),
    createdBy: uuid("created_by")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    index().on(t.actorId, t.fromDate, t.toDate),
    check("time_absence_dates", sql`${t.toDate} >= ${t.fromDate}`),
    check(
      "time_absence_half_day",
      sql`not ${t.halfDay} or ${t.fromDate} = ${t.toDate}`,
    ),
  ],
);

export const timeBudgetAlert = pgTable(
  "time_budget_alert",
  {
    id: id(),
    createdAt: created(),
    projectId: uuid("project_id")
      .notNull()
      .references(() => project.id, { onDelete: "cascade" }),
    unit: text("unit").$type<"hours" | "money">().notNull(),
    period: text("period").notNull(),
    threshold: integer("threshold").notNull(),
    usedValue: bigint("used_value", { mode: "number" }).notNull(),
    limitValue: bigint("limit_value", { mode: "number" }).notNull(),
    triggeredAt: time("triggered_at").notNull(),
  },
  (t) => [
    uniqueIndex("time_budget_alert_unique").on(
      t.projectId,
      t.unit,
      t.period,
      t.threshold,
    ),
    check("time_budget_alert_threshold", sql`${t.threshold} in (75, 90, 100)`),
  ],
);

export const timeSuggestionDismissal = pgTable(
  "time_suggestion_dismissal",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    day: date("day").notNull(),
    fingerprint: text("fingerprint").notNull(),
  },
  (t) => [
    uniqueIndex("time_suggestion_dismissal_unique").on(
      t.actorId,
      t.day,
      t.fingerprint,
    ),
  ],
);

// ---- Shared memory, playbooks, upkeep and decay ----

export type DocPlaybookStep = {
  title: string;
  body?: string | null;
  weight?: "big" | "hard" | "easy";
  defaultAssignee?: "owner" | "agent" | "nobody";
  dayOffset?: number;
  requiresApproval?: boolean;
};

export type DocPlaybook = {
  purpose: string;
  whenToUse: string;
  requires: string[];
  steps: DocPlaybookStep[];
};

export type MemoryImportStats = {
  total: number;
  filed: number;
  droppedDuplicates: number;
  lowConfidence: number;
  draftPages: number;
  matchedPages: number;
  standSuggestions?: number;
  draftTasks?: number;
  /** Tasks not filed because the person's draft pile was full. */
  heldBackTasks?: number;
};

export type MemoryImportSidecarItem = {
  doc?: string;
  title?: string;
  text: string;
  source: string;
  at?: string;
  confidence: number;
  reason: string;
};

export type DocCorrection = {
  passage: string;
  replacement: string;
  ref: string;
  label: string;
  quote: string;
  reason: string;
};

export type MemoryDigestLineData =
  | { kind: "doc_correction"; title: string; source: string }
  | { kind: "doc_merge"; title: string; author: string }
  | { kind: "doc_stand"; title: string; author: string }
  | { kind: "doc_draft"; title: string; author: string }
  | { kind: "stale_doc"; title: string; days: number }
  | { kind: "fact_flag"; title: string; flag: string }
  | { kind: "dormant_project"; name: string; days: number }
  | { kind: "broken_links"; count: number; doc: string }
  | {
      kind: "task_duplicates";
      pairs: { a: number; b: number; title: string }[];
      more: number;
    }
  | { kind: "more"; count: string };

export type MemoryDigestLine = {
  id: string;
  kind:
    | "dormant_project"
    | "stale_doc"
    | "doc_suggestion"
    | "doc_draft"
    | "lint"
    | "task_duplicates"
    | "fact_flag"
    | "more";
  label: string;
  ref: string;
  actionId: string;
  resolved?: boolean;
  resolution?: string;
  /** Structured facts so the digest line renders in the reader's language. */
  data?: MemoryDigestLineData;
  /** A nightly correction, shown in full so accepting it in place is honest. */
  correction?: Pick<
    DocCorrection,
    "passage" | "replacement" | "label" | "quote"
  >;
};

export const memorySettingsId = "00000000-0000-4000-8000-000000000002";
export const memorySettings = pgTable(
  "memory_settings",
  {
    id: uuid("id").default(memorySettingsId).primaryKey(),
    createdAt: created(),
    projectDormantDays: integer("project_dormant_days").notNull().default(14),
    pageVerifyDays: integer("page_verify_days").notNull().default(180),
    playbookVerifyDays: integer("playbook_verify_days").notNull().default(90),
    staleFadeGraceDays: integer("stale_fade_grace_days").notNull().default(30),
    draftExpireDays: integer("draft_expire_days").notNull().default(14),
    agentMaxPagesPerDay: integer("agent_max_pages_per_day")
      .notNull()
      .default(5),
    agentMaxSuggestionsPerDay: integer("agent_max_suggestions_per_day")
      .notNull()
      .default(10),
    standMaxChars: integer("stand_max_chars").notNull().default(1800),
    agentNotesMaxChars: integer("agent_notes_max_chars")
      .notNull()
      .default(4000),
    oversizedDocChars: integer("oversized_doc_chars").notNull().default(12000),
    standDriftEntries: integer("stand_drift_entries").notNull().default(3),
    upkeepHourBerlin: integer("upkeep_hour_berlin").notNull().default(2),
    digestHourBerlin: integer("digest_hour_berlin").notNull().default(8),
    // Nothing that existed before this moment fades until its period has
    // passed again from here (set when the migration runs).
    rolloutAt: time("rollout_at").notNull().defaultNow(),
  },
  (t) => [
    check(
      "memory_settings_singleton",
      sql`${t.id} = '${sql.raw(memorySettingsId)}'::uuid`,
    ),
    check(
      "memory_settings_bounds",
      sql`${t.projectDormantDays} between 1 and 365 and ${t.pageVerifyDays} between 7 and 730 and ${t.playbookVerifyDays} between 7 and 365 and ${t.staleFadeGraceDays} between 1 and 180 and ${t.draftExpireDays} between 1 and 180 and ${t.agentMaxPagesPerDay} between 1 and 100 and ${t.agentMaxSuggestionsPerDay} between 1 and 200 and ${t.standMaxChars} between 300 and 4000 and ${t.agentNotesMaxChars} between 500 and 12000 and ${t.oversizedDocChars} between 2000 and 100000 and ${t.standDriftEntries} between 1 and 50 and ${t.upkeepHourBerlin} between 0 and 23 and ${t.digestHourBerlin} between 0 and 23`,
    ),
  ],
);

export const memoryImport = pgTable(
  "memory_import",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    label: text("label").notNull(),
    sourceId: uuid("source_id").references(() => source.id),
    eventId: uuid("event_id").references(() => event.id),
    stats: jsonb("stats").$type<MemoryImportStats>().notNull(),
    sidecar: jsonb("sidecar")
      .$type<MemoryImportSidecarItem[]>()
      .notNull()
      .default(sql`'[]'::jsonb`),
    revertedAt: time("reverted_at"),
    revertedBy: uuid("reverted_by").references(() => actor.id),
  },
  (t) => [index().on(t.createdAt)],
);

export const docEntry = pgTable(
  "doc_entry",
  {
    id: id(),
    createdAt: created(),
    docId: uuid("doc_id")
      .notNull()
      .references(() => doc.id),
    at: time("at").notNull(),
    kind: docEntryKind("kind").notNull().default("note"),
    text: text("text").notNull(),
    source: text("source").notNull(),
    sourceRef: text("source_ref"),
    quote: text("quote"),
    saidBy: text("said_by"),
    status: text("status"),
    confidence: numeric("confidence", { mode: "number" }),
    reviewState: docEntryReview("review_state").notNull().default("accepted"),
    reviewedBy: uuid("reviewed_by").references(() => actor.id),
    reviewedAt: time("reviewed_at"),
    importId: uuid("import_id").references(() => memoryImport.id),
    supersededById: uuid("superseded_by_id").references(
      (): AnyPgColumn => docEntry.id,
    ),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
  },
  (t) => [
    index().on(t.docId, t.at),
    index().on(t.importId),
    index().on(t.reviewState),
    index("doc_entry_search_de")
      .using("gin", sql`to_tsvector('german', ${t.text})`)
      .where(sql`${t.reviewState} = 'accepted'`),
    index("doc_entry_search_simple")
      .using("gin", sql`to_tsvector('simple', ${t.text})`)
      .where(sql`${t.reviewState} = 'accepted'`),
  ],
);

export const docLink = pgTable(
  "doc_link",
  {
    id: id(),
    createdAt: created(),
    fromDocId: uuid("from_doc_id")
      .notNull()
      .references(() => doc.id, { onDelete: "cascade" }),
    targetKind: docLinkTargetKind("target_kind").notNull(),
    targetDocId: uuid("target_doc_id").references(() => doc.id, {
      onDelete: "set null",
    }),
    targetProjectId: uuid("target_project_id").references(() => project.id, {
      onDelete: "set null",
    }),
    targetTaskId: uuid("target_task_id").references(() => task.id, {
      onDelete: "set null",
    }),
    rawTarget: text("raw_target").notNull(),
    label: text("label"),
  },
  (t) => [
    index().on(t.fromDocId),
    index().on(t.targetDocId),
    index().on(t.targetProjectId),
    index().on(t.targetTaskId),
  ],
);

export const docSuggestion = pgTable(
  "doc_suggestion",
  {
    id: id(),
    createdAt: created(),
    docId: uuid("doc_id")
      .notNull()
      .references(() => doc.id),
    authorId: uuid("author_id")
      .notNull()
      .references(() => actor.id),
    recipientId: uuid("recipient_id")
      .notNull()
      .references(() => actor.id),
    title: text("title"),
    standMd: text("stand_md"),
    agentNotes: text("agent_notes"),
    bodyMd: text("body_md"),
    kind: docKind("kind"),
    playbook: jsonb("playbook").$type<DocPlaybook>(),
    base: jsonb("base")
      .$type<{
        title?: string;
        standMd?: string | null;
        agentNotes?: string | null;
        bodyMd?: string;
        kind?: string;
        playbook?: DocPlaybook | null;
        standSources?: string[];
        mergeUpdatedAt?: string;
      }>()
      .notNull(),
    standSources: text("stand_sources").array(),
    // A merge proposal: applying it archives this page into docId.
    mergeDocId: uuid("merge_doc_id").references((): AnyPgColumn => doc.id),
    reason: text("reason"),
    importId: uuid("import_id").references(() => memoryImport.id),
    /**
     * A correction the nightly source check proposes: the passage of the
     * Stand a source contradicts, its replacement, the source and its literal
     * quote. Applying the suggestion records it as a Verlauf entry.
     */
    correction: jsonb("correction").$type<DocCorrection>(),
    resolvedAt: time("resolved_at"),
    resolvedBy: uuid("resolved_by").references(() => actor.id),
    resolution: text("resolution").$type<
      "applied" | "dismissed" | "expired" | "reverted"
    >(),
  },
  (t) => [
    index().on(t.docId, t.resolvedAt),
    index().on(t.recipientId, t.resolvedAt),
    index().on(t.authorId, t.createdAt),
  ],
);

export const memoryDigest = pgTable(
  "memory_digest",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    dayBerlin: date("day_berlin").notNull(),
    lines: jsonb("lines").$type<MemoryDigestLine[]>().notNull(),
    summaryText: text("summary_text").notNull(),
  },
  (t) => [uniqueIndex().on(t.actorId, t.dayBerlin)],
);

export const memoryUpkeepRun = pgTable("memory_upkeep_run", {
  id: id(),
  createdAt: created(),
  dayBerlin: date("day_berlin").notNull().unique(),
  ranAt: time("ran_at").notNull(),
  summary: jsonb("summary").$type<Record<string, unknown>>().notNull(),
});

// Each Zack deployment hosts one workspace. Its independent identity binds encrypted rows.
export const keyWorkspace = pgTable(
  "key_workspace",
  {
    singleton: boolean("singleton").primaryKey().default(true),
    identity: uuid("identity").notNull().defaultRandom(),
  },
  (t) => [check("key_workspace_singleton", sql`${t.singleton}`)],
);

export const keyGroup = pgTable("key_group", {
  id: id(),
  createdAt: created(),
  name: text("name").notNull().unique(),
  members: uuid("members").array().notNull(),
});
export const keyBundle = pgTable("key_bundle", {
  id: id(),
  createdAt: created(),
  ownerId: uuid("owner_id")
    .notNull()
    .references(() => actor.id),
  name: text("name").notNull().unique(),
  purpose: text("purpose").notNull(),
  variables: text("variables").array().notNull(),
  rotationUrl: text("rotation_url"),
  machines: text("machines").array().notNull(),
  roles: text("roles").array().notNull().default(sql`'{}'`),
  groups: uuid("groups").array().notNull().default(sql`'{}'`),
  alwaysAsk: boolean("always_ask").notNull().default(false),
  aliases: jsonb("aliases")
    .$type<Record<string, string>>()
    .notNull()
    .default({}),
  lowRisk: boolean("low_risk").notNull().default(false),
  revision: integer("revision").notNull().default(1),
  standing: uuid("standing").array().notNull().default(sql`'{}'`),
  rules: jsonb("rules").$type<Record<string, number>>().notNull().default({}),
  archivedAt: time("archived_at"),
});

export const keyLease = pgTable("key_lease", {
  vouched: boolean("vouched").notNull(),
  batchId: uuid("batch_id").notNull(),
  requesterId: uuid("requester_id")
    .notNull()
    .references(() => actor.id),
  stage: text("stage", {
    enum: ["person", "owner", "ready", "refused"],
  }).notNull(),
  reviewId: uuid("review_id"),
  ownerApproved: boolean("owner_approved").notNull().default(false),
  requested: text("requested").array().notNull(),
  selected: text("selected").array().notNull(),
  context: jsonb("context")
    .$type<{
      reason: string;
      taskId: string | null;
      runId: string | null;
      deadline: string;
      /** What the deciding person wrote, for the agent. */
      note?: string;
      /** The asker took the request back, with this reason. */
      withdrawn?: string;
      /** The requester ended its own grant early (request.stop). */
      endedByRequester?: boolean;
      /** The agent installation that asked; only its session hears the key signal. */
      askedFrom?: string | null;
    }>()
    .notNull(),
  id: uuid("id").primaryKey(),
  scope: jsonb("scope")
    .$type<{
      workerId: string | null;
      needsOwner: boolean;
    }>()
    .notNull(),
  createdAt: created(),
  bundleId: uuid("bundle_id")
    .references(() => keyBundle.id)
    .notNull(),
  personId: uuid("person_id")
    .references(() => actor.id)
    .notNull(),
  revision: integer("revision").notNull(),
  machine: text("machine"),
  // Keep the installation ID even when its connection is removed.
  connectionId: uuid("connection_id"),
  reusedId: uuid("reused_id").references((): AnyPgColumn => keyLease.id),
  originId: uuid("origin_id").references((): AnyPgColumn => keyLease.id),
  minutes: integer("minutes").notNull(),
  automatic: boolean("automatic").notNull(),
  fetched: text("fetched").array().notNull().default(sql`'{}'`),
  expiresAt: time("expires_at"),
  revokedAt: time("revoked_at"),
  remindedAt: time("reminded_at"),
});
export const sshRegistration = pgTable("ssh_registration", {
  id: uuid("id")
    .primaryKey()
    .references(() => actor.id),
  createdAt: created(),
  publicKey: text("public_key").notNull(),
  fingerprint: text("fingerprint").notNull(),
  requestId: uuid("request_id")
    .notNull()
    .references(() => request.id, { onDelete: "cascade" }),
});

export const keyVersion = pgTable(
  "key_version",
  {
    id: id(),
    createdAt: created(),
    bundleId: uuid("bundle_id")
      .references(() => keyBundle.id)
      .notNull(),
    name: text("name").notNull(),
    version: integer("version").notNull(),
    ciphertext: text("ciphertext").notNull(),
    wrapped: text("wrapped").notNull(),
  },
  (t) => [uniqueIndex().on(t.bundleId, t.name, t.version)],
);
export const keyAccess = pgTable(
  "key_access",
  {
    id: id(),
    createdAt: created(),
    actorId: uuid("actor_id")
      .references(() => actor.id)
      .notNull(),
    bundleId: uuid("bundle_id").references(() => keyBundle.id),
    action: text("action").notNull(),
    names: text("names").array().notNull(),
  },
  (t) => [index().on(t.actorId, t.createdAt)],
);

// Background model use: one monthly budget, the resolved model per tier and a
// ledger of every call. Owned by packages/core/src/ai.
export const aiTierName = ["fast", "balanced", "deep"] as const;
export type AiTierName = (typeof aiTierName)[number];
export const workspaceSettingId = "00000000-0000-4000-8000-000000000002";
export const workspaceSetting = pgTable(
  "workspace_setting",
  {
    id: uuid("id").default(workspaceSettingId).primaryKey(),
    createdAt: created(),
    // US cents per calendar month (Europe/Berlin), the currency Anthropic bills in.
    aiBudgetCents: integer("ai_budget_cents").notNull().default(3000),
    // Owner override per tier: a model id used instead of the newest one.
    aiTierModels: jsonb("ai_tier_models")
      .$type<Partial<Record<AiTierName, string>>>()
      .notNull()
      .default({}),
    // Month (YYYY-MM) in which the owner was last told about the soft or hard limit.
    aiNotices: jsonb("ai_notices")
      .$type<{ soft?: string; hard?: string }>()
      .notNull()
      .default({}),
    // The last provider problem as one German sentence; cleared by the next good call.
    aiProblem: text("ai_problem"),
    aiProblemAt: time("ai_problem_at"),
  },
  (t) => [
    check(
      "workspace_setting_singleton",
      sql`${t.id} = '${sql.raw(workspaceSettingId)}'::uuid`,
    ),
    check(
      "workspace_setting_ai_budget",
      sql`${t.aiBudgetCents} between 0 and 10000000`,
    ),
  ],
);
export const aiTier = pgTable("ai_tier", {
  id: id(),
  createdAt: created(),
  tier: text("tier").$type<AiTierName>().notNull().unique(),
  model: text("model").notNull(),
  // api: newest of the family from the Models API; pinned: known-good fallback; override: set by the owner.
  // none: the Models API answered but offered nothing suitable.
  origin: text("origin")
    .$type<"api" | "pinned" | "override" | "none">()
    .notNull(),
  resolvedAt: time("resolved_at").notNull(),
  checkedAt: time("checked_at").notNull(),
});
export const aiUsage = pgTable(
  "ai_usage",
  {
    id: id(),
    at: time("at").notNull().defaultNow(),
    job: text("job").notNull(),
    tier: text("tier").$type<AiTierName>().notNull(),
    model: text("model").notNull(),
    // reserved: admitted, not sent yet. sent: on its way; both count with
    // their upper bound. done: the real cost.
    // released: never sent, or Anthropic said it did not run it; nothing billed.
    // estimated: the outcome is unknown (no answer, crash), the upper bound stays booked.
    status: text("status")
      .$type<"reserved" | "sent" | "done" | "released" | "estimated">()
      .notNull()
      .default("reserved"),
    inputTokens: integer("input_tokens").notNull().default(0),
    cacheReadTokens: integer("cache_read_tokens").notNull().default(0),
    cacheWriteTokens: integer("cache_write_tokens").notNull().default(0),
    outputTokens: integer("output_tokens").notNull().default(0),
    // Millionths of a US dollar.
    costMicros: bigint("cost_micros", { mode: "number" }).notNull(),
    sourceId: uuid("source_id").references(() => source.id, {
      onDelete: "set null",
    }),
  },
  (t) => [index().on(t.at), index().on(t.job, t.at), index().on(t.status)],
);

// ── Invitations ─────────────────────────────────────────────────────────
// An owner invited this address: it may sign in from now on (beside
// ZACK_ALLOWED_EMAILS / ZACK_ALLOWED_DOMAINS), and the mailed link signs the
// person in once before it expires. Withdrawing deletes the row.
export const invitation = pgTable(
  "invitation",
  {
    id: id(),
    createdAt: created(),
    /** Lower case. */
    email: text("email").notNull().unique(),
    actorId: uuid("actor_id")
      .notNull()
      .references(() => actor.id),
    invitedBy: uuid("invited_by")
      .notNull()
      .references(() => actor.id),
    /** Whether this invitation created the person, so withdrawing removes it. */
    createdActor: boolean("created_actor").notNull().default(false),
    language: text("language").$type<Language>().notNull(),
    /** When the current link was made; its mail goes out after the commit. */
    issuedAt: time("issued_at").notNull(),
    /** When the provider took the current link's mail. */
    sentAt: time("sent_at"),
    /** When the current link's mail could not be sent. */
    failedAt: time("failed_at"),
    /** SHA-256 of the mailed token; null once used. */
    tokenHash: text("token_hash").unique(),
    expiresAt: time("expires_at").notNull(),
  },
  (t) => [index().on(t.actorId)],
);
// --- Agent connections (OAuth for agents) -----------------------------------
// Better Auth's OAuth provider, JWT and device-authorization tables. Field names
// follow Better Auth's models; the adapter maps them by property name.
const authTime = (name: string) => timestamp(name, { withTimezone: true });
export const jwks = pgTable("jwks", {
  id: text("id").primaryKey(),
  publicKey: text("public_key").notNull(),
  privateKey: text("private_key").notNull(),
  createdAt: authTime("created_at").notNull(),
  expiresAt: authTime("expires_at"),
  alg: text("alg"),
  crv: text("crv"),
});
export const oauthClient = pgTable(
  "oauth_client",
  {
    id: text("id").primaryKey(),
    clientId: text("client_id").notNull().unique(),
    clientSecret: text("client_secret"),
    clientDiscoveryId: text("client_discovery_id"),
    disabled: boolean("disabled").default(false),
    skipConsent: boolean("skip_consent"),
    enableEndSession: boolean("enable_end_session"),
    subjectType: text("subject_type"),
    scopes: text("scopes").array(),
    clientCredentialsScopes: text("client_credentials_scopes").array(),
    userId: text("user_id").references(() => user.id, { onDelete: "cascade" }),
    createdAt: authTime("created_at"),
    updatedAt: authTime("updated_at"),
    name: text("name"),
    uri: text("uri"),
    icon: text("icon"),
    contacts: text("contacts").array(),
    tos: text("tos"),
    policy: text("policy"),
    softwareId: text("software_id"),
    softwareVersion: text("software_version"),
    softwareStatement: text("software_statement"),
    redirectUris: text("redirect_uris").array().notNull(),
    postLogoutRedirectUris: text("post_logout_redirect_uris").array(),
    backchannelLogoutUri: text("backchannel_logout_uri"),
    backchannelLogoutSessionRequired: boolean(
      "backchannel_logout_session_required",
    ),
    tokenEndpointAuthMethod: text("token_endpoint_auth_method"),
    applicationType: text("application_type"),
    jwks: text("jwks"),
    jwksUri: text("jwks_uri"),
    grantTypes: text("grant_types").array(),
    responseTypes: text("response_types").array(),
    requirePKCE: boolean("require_pkce"),
    dpopBoundAccessTokens: boolean("dpop_bound_access_tokens").default(false),
    referenceId: text("reference_id"),
    metadata: jsonb("metadata"),
  },
  (t) => [index().on(t.userId)],
);
export const oauthResource = pgTable("oauth_resource", {
  id: text("id").primaryKey(),
  identifier: text("identifier").notNull().unique(),
  name: text("name").notNull(),
  accessTokenTtl: integer("access_token_ttl"),
  refreshTokenTtl: integer("refresh_token_ttl"),
  signingAlgorithm: text("signing_algorithm"),
  signingKeyId: text("signing_key_id"),
  allowedScopes: text("allowed_scopes").array(),
  customClaims: jsonb("custom_claims"),
  dpopBoundAccessTokensRequired: boolean(
    "dpop_bound_access_tokens_required",
  ).default(false),
  disabled: boolean("disabled").default(false),
  createdAt: authTime("created_at"),
  updatedAt: authTime("updated_at"),
  policyVersion: integer("policy_version").default(1),
  metadata: jsonb("metadata"),
});
export const oauthClientResource = pgTable(
  "oauth_client_resource",
  {
    id: text("id").primaryKey(),
    clientId: text("client_id")
      .notNull()
      .references(() => oauthClient.clientId, { onDelete: "cascade" }),
    resourceId: text("resource_id")
      .notNull()
      .references(() => oauthResource.identifier, { onDelete: "cascade" }),
    metadata: jsonb("metadata"),
    createdAt: authTime("created_at"),
  },
  (t) => [uniqueIndex().on(t.clientId, t.resourceId), index().on(t.resourceId)],
);
export const oauthRefreshToken = pgTable(
  "oauth_refresh_token",
  {
    id: text("id").primaryKey(),
    token: text("token").notNull().unique(),
    clientId: text("client_id")
      .notNull()
      .references(() => oauthClient.clientId, { onDelete: "cascade" }),
    sessionId: text("session_id").references(() => session.id, {
      onDelete: "set null",
    }),
    userId: text("user_id")
      .notNull()
      .references(() => user.id, { onDelete: "cascade" }),
    referenceId: text("reference_id"),
    authorizationCodeId: text("authorization_code_id"),
    resources: text("resources").array(),
    requestedUserInfoClaims: text("requested_user_info_claims").array(),
    expiresAt: authTime("expires_at"),
    createdAt: authTime("created_at"),
    revoked: authTime("revoked"),
    rotatedAt: authTime("rotated_at"),
    rotationReplayResponse: text("rotation_replay_response"),
    rotationReplayExpiresAt: authTime("rotation_replay_expires_at"),
    authTime: authTime("auth_time"),
    confirmation: jsonb("confirmation"),
    scopes: text("scopes").array().notNull(),
  },
  (t) => [
    index().on(t.clientId),
    index().on(t.sessionId),
    index().on(t.userId),
    index().on(t.authorizationCodeId),
  ],
);
export const oauthAccessToken = pgTable(
  "oauth_access_token",
  {
    id: text("id").primaryKey(),
    token: text("token").unique(),
    clientId: text("client_id")
      .notNull()
      .references(() => oauthClient.clientId, { onDelete: "cascade" }),
    sessionId: text("session_id").references(() => session.id, {
      onDelete: "set null",
    }),
    userId: text("user_id").references(() => user.id, { onDelete: "cascade" }),
    referenceId: text("reference_id"),
    authorizationCodeId: text("authorization_code_id"),
    resources: text("resources").array(),
    requestedUserInfoClaims: text("requested_user_info_claims").array(),
    refreshId: text("refresh_id").references(() => oauthRefreshToken.id, {
      onDelete: "cascade",
    }),
    expiresAt: authTime("expires_at"),
    createdAt: authTime("created_at"),
    revoked: authTime("revoked"),
    confirmation: jsonb("confirmation"),
    scopes: text("scopes").array().notNull(),
  },
  (t) => [
    index().on(t.clientId),
    index().on(t.sessionId),
    index().on(t.userId),
    index().on(t.authorizationCodeId),
    index().on(t.refreshId),
  ],
);
export const oauthConsent = pgTable(
  "oauth_consent",
  {
    id: text("id").primaryKey(),
    clientId: text("client_id")
      .notNull()
      .references(() => oauthClient.clientId, { onDelete: "cascade" }),
    userId: text("user_id").references(() => user.id, { onDelete: "cascade" }),
    referenceId: text("reference_id"),
    resources: text("resources").array(),
    requestedUserInfoClaims: text("requested_user_info_claims").array(),
    scopes: text("scopes").array().notNull(),
    createdAt: authTime("created_at"),
    updatedAt: authTime("updated_at"),
  },
  (t) => [index().on(t.clientId), index().on(t.userId)],
);
export const oauthClientAssertion = pgTable("oauth_client_assertion", {
  id: text("id").primaryKey(),
  expiresAt: authTime("expires_at").notNull(),
});
export const deviceCode = pgTable("device_code", {
  id: text("id").primaryKey(),
  deviceCode: text("device_code").notNull().unique(),
  userCode: text("user_code").notNull().unique(),
  userId: text("user_id"),
  expiresAt: authTime("expires_at").notNull(),
  status: text("status").notNull(),
  lastPolledAt: authTime("last_polled_at"),
  pollingInterval: integer("polling_interval"),
  clientId: text("client_id"),
  scope: text("scope"),
  resources: text("resources").array(),
  oauthClientId: text("oauth_client_id"),
  // Zack's own columns: where the request came from, shown on the consent page.
  requestIp: text("request_ip"),
  requestAgent: text("request_agent"),
  replacement: jsonb("replacement").$type<{ connectionId?: string }>(),
});

/**
 * One approved (or pending) link between an OAuth client on some machine and
 * an agent actor. The human who approves owns the agent. Requests carry the
 * client's own, unverified claims about harness and machine.
 */
export const agentConnection = pgTable(
  "agent_connection",
  {
    id: id(),
    createdAt: created(),
    clientId: text("client_id")
      .notNull()
      .references(() => oauthClient.clientId, { onDelete: "cascade" }),
    ownerId: uuid("owner_id")
      .notNull()
      .references(() => actor.id),
    agentId: uuid("agent_id")
      .notNull()
      .references(() => actor.id),
    wakeEnabled: boolean("wake_enabled").notNull().default(true),
    /** Namespaced scopes, e.g. `zack:read zack:work`; see core/src/access.ts. */
    scopes: text("scopes").array().notNull(),
    /**
     * What the agent can do from this machine, in plain words, declared at
     * connect time and editable by the human ("Shell auf toni-mbp",
     * "Browser mit deinen Logins"). Shown to the human under Agents and to
     * the agent in `me`; no work routing reads it yet.
     */
    capabilities: text("capabilities").array().notNull().default([]),
    /**
     * Per harness, whether it will run Zack's hooks on that machine, as the
     * CLI last found it (`HookState` in core/src/access.ts). Reported by the
     * agent at connect and by `zack doctor`; the Agents row names a harness
     * that still waits for the person's approval.
     */
    hooks: jsonb("hooks").$type<ConnectionHooks>().notNull().default({}),
    expiresAt: time("expires_at"),
    lastUsedAt: time("last_used_at"),
    revokedAt: time("revoked_at"),
    /**
     * SHA-256 (base64url) of the exact grant this approval was made for: the
     * device code or the authorization code. Its first tokens are minted only
     * for that grant, never for a later approval of the same client.
     */
    grantHash: text("grant_hash").unique(),
    replacesConnection: uuid("replaces_connection"),
    /**
     * When its first tokens were issued. Until then the connection is
     * pending: not listed, not usable, never announced.
     */
    issuedAt: time("issued_at"),
  },
  (t) => [
    uniqueIndex("agent_connection_active")
      .on(t.clientId, t.ownerId)
      .where(sql`${t.revokedAt} is null`),
    index().on(t.agentId),
  ],
);

/**
 * A single-use code inside a copied connect prompt (`/a/zp_…`): the person
 * who copied it approves by copying. Only the SHA-256 of the code is kept.
 * Not audited (the event log must not hold secrets); the connection it
 * creates is.
 */
export const pairingCode = pgTable(
  "pairing_code",
  {
    id: id(),
    createdAt: created(),
    ownerId: uuid("owner_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    codeHash: text("code_hash").notNull().unique(),
    expiresAt: time("expires_at").notNull(),
    usedAt: time("used_at"),
    /** The first replay of a used code; later ones change nothing. */
    replayedAt: time("replayed_at"),
    connectionId: uuid("connection_id").references(() => agentConnection.id, {
      onDelete: "set null",
    }),
  },
  (t) => [index().on(t.ownerId)],
);

export const harnessSession = pgTable(
  "harness_session",
  {
    id: id(),
    connectionId: uuid("connection_id")
      .notNull()
      .references(() => agentConnection.id, { onDelete: "cascade" }),
    harness: text("harness").notNull(),
    session: text("session").notNull(),
    taskId: uuid("task_id").references(() => task.id, { onDelete: "set null" }),
    thread: text("thread"),
    machine: text("machine").notNull(),
    generation: integer("generation").notNull().default(0),
    state: text("state").notNull(),
    lastSeen: time("last_seen").notNull(),
  },
  (t) => [uniqueIndex().on(t.connectionId, t.harness, t.session)],
);

export const sessionSubject = pgTable(
  "session_subject",
  {
    id: id(),
    condition: text("condition").notNull(),
    satisfied: bigint("satisfied", { mode: "number" }),
    agentId: uuid("agent_id")
      .notNull()
      .references(() => actor.id, { onDelete: "cascade" }),
    subject: uuid("subject").notNull(),
    sessionId: uuid("session_id")
      .notNull()
      .references(() => harnessSession.id, { onDelete: "cascade" }),
  },
  (t) => [
    uniqueIndex()
      .on(t.sessionId, t.subject, t.condition)
      .where(sql`${t.satisfied} is null`),
    index().on(t.agentId, t.subject),
    index().on(t.satisfied),
  ],
);

export const sessionSignal = pgTable(
  "session_signal",
  {
    cursor: bigint("cursor", { mode: "number" })
      .notNull()
      .references(() => agentSignal.cursor, { onDelete: "cascade" }),
    sessionId: uuid("session_id")
      .notNull()
      .references(() => harnessSession.id, { onDelete: "cascade" }),
    recipient: text("recipient").notNull().default("any"),
    batch: uuid("batch").notNull(),
    status: text("status").notNull(),
    reason: text("reason"),
    at: time("at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.cursor, t.recipient] }),
    index().on(t.sessionId, t.at),
    index().on(t.batch),
  ],
);

/** One log entry per session, batch and disposition. It survives later receipt retries. */
export const sessionWake = pgTable(
  "session_wake",
  {
    id: id(),
    sessionId: uuid("session_id")
      .notNull()
      .references(() => harnessSession.id, { onDelete: "cascade" }),
    cursor: bigint("cursor", { mode: "number" })
      .notNull()
      .references(() => agentSignal.cursor, { onDelete: "cascade" }),
    at: time("at").notNull(),
    generation: integer("generation").notNull().default(0),
    awaitingStart: boolean("awaiting_start").notNull().default(false),
    mode: text("mode").notNull(),
    status: text("status").notNull(),
    reason: text("reason"),
  },
  (t) => [index().on(t.sessionId, t.at)],
);
