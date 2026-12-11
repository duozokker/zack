import { type Db, type SlackReceipt, schema } from "@zack/core";
import { and, eq, sql } from "drizzle-orm";
import { SlackApiError } from "./client";
import type { Job } from "./conversation";

const knownTypes = new Set([
  "event_callback",
  "url_verification",
  "app_rate_limited",
  "agent_session_stopped",
  "app_home_opened",
  "link_shared",
  "app_mention",
  "message",
  "message_action",
  "block_actions",
  "view_submission",
  "view_closed",
  "shortcut",
  "file_shared",
  "reaction_added",
  "reaction_removed",
  "app_uninstalled",
  "/zack",
]);

export function object(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

const slackFields = new Set([
  "type",
  "token",
  "team_id",
  "context_team_id",
  "context_enterprise_id",
  "api_app_id",
  "authorizations",
  "event",
  "event_id",
  "event_time",
  "event_context",
  "is_ext_shared_channel",
  "challenge",
  "minute_rate_limited",
  "bot_id",
  "subtype",
  "user",
  "channel",
  "channel_type",
  "ts",
  "thread_ts",
  "text",
  "tab",
  "files",
  "links",
  "message_ts",
  "event_ts",
  "source",
  "team",
  "enterprise",
  "is_enterprise_install",
  "actions",
  "container",
  "message",
  "view",
  "state",
  "trigger_id",
  "callback_id",
  "response_url",
  "command",
  "user_id",
  "channel_id",
  "enterprise_id",
  "enterprise_name",
  "team_domain",
  "channel_name",
  "user_name",
]);

function fields(body?: Record<string, unknown>) {
  const keys = Object.keys(body ?? {});
  const known = keys.filter((key) => slackFields.has(key)).sort();
  // Unknown JSON keys can contain user-controlled values as well.
  return known.length === keys.length ? known : [...known, "(weitere Felder)"];
}

export function slackReceipt(
  request: SlackReceipt["request"],
  body?: Record<string, unknown>,
  event?: Record<string, unknown>,
): SlackReceipt {
  const type = event ? event.type : (body?.type ?? body?.command);
  return {
    request,
    eventType:
      typeof type === "string"
        ? knownTypes.has(type)
          ? type
          : "unknown"
        : null,
    fields: fields(body),
    eventFields: fields(event),
    workspace: null,
  };
}

export function slackProblem(reason: string) {
  return { reason, at: new Date().toISOString() };
}

export function slackFailureReason(error: unknown) {
  if (!(error instanceof SlackApiError)) return "processing_failed";
  switch (error.code) {
    case "invalid_auth":
    case "not_authed":
    case "token_revoked":
    case "token_expired":
      return "slack_auth";
    case "missing_scope":
    case "no_permission":
    case "not_in_channel":
    case "channel_not_found":
      return "slack_permissions";
    default:
      return /^http_5\d\d$/u.test(error.code)
        ? "slack_unavailable"
        : "slack_api_failed";
  }
}

async function updateHealth(db: Db, job: Job, change: Record<string, unknown>) {
  if (!job.state?.slackReceipt) return;
  await db
    .update(schema.slackJob)
    .set({
      state: sql`coalesce(${schema.slackJob.state}, '{}'::jsonb) || ${JSON.stringify(change)}::jsonb`,
    })
    .where(
      and(
        eq(schema.slackJob.id, job.id),
        eq(schema.slackJob.attempts, job.attempts),
      ),
    );
}

export const recordSlackProblem = (db: Db, job: Job, reason: string) =>
  updateHealth(db, job, { slackProblem: slackProblem(reason) });

export const recordSlackReply = (db: Db, job: Job) =>
  updateHealth(db, job, { slackReplyAt: new Date().toISOString() });

// Receipt-only rows are disposable diagnostics. Job rows also serve as the
// worker's deduplication and retry history, so never remove them here.
export async function pruneSlackReceipts(db: Db) {
  await db.execute(sql`
    with receipts as (
      select id, created_at,
        state->'slackReceipt'->>'workspace' as workspace,
        state->'slackReceipt'->>'request' as request,
        state->'slackProblem'->>'at' as problem_at,
        state->>'slackReplyAt' as reply_at
      from ${schema.slackJob}
      where id like 'receipt:%' and payload is null
    ), ranked as (
      select *,
        row_number() over (
          partition by (problem_at is not null) order by created_at desc, id desc
        ) as recent,
        row_number() over (
          partition by workspace, request order by created_at desc, id desc
        ) as latest_receipt,
        row_number() over (
          partition by workspace order by reply_at desc nulls last, id desc
        ) as latest_reply,
        row_number() over (
          partition by workspace order by problem_at desc nulls last, id desc
        ) as latest_problem
      from receipts
    )
    delete from ${schema.slackJob}
    using ranked
    where ${schema.slackJob.id} = ranked.id
      and ${schema.slackJob.payload} is null
      and latest_receipt > 1
      and (reply_at is null or latest_reply > 1)
      and (problem_at is null or latest_problem > 1)
      and case when problem_at is null
        then ranked.created_at < now() - interval '24 hours' or recent > 2000
        else ranked.created_at < now() - interval '30 days' or recent > 1000
      end
  `);
}
