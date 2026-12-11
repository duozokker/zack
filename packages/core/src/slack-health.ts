import { type Language, t } from "@zack/i18n";
import { and, desc, sql } from "drizzle-orm";
import type { Db } from "./db/index.ts";
import { slackJob } from "./db/schema.ts";

export type SlackReceipt = {
  request: "events" | "interactions" | "commands";
  eventType: string | null;
  fields: string[];
  eventFields: string[];
  workspace: string | null;
};

type SlackHealth = {
  configured: boolean;
  workspace: string | null;
  lastEventAt: string | null;
  lastReplyAt: string | null;
  lastProblem:
    | (Omit<SlackReceipt, "workspace"> & {
        at: string;
        reason: string;
        message: string;
      })
    | null;
};

const adviceKeys = {
  unmapped_user: "serverErrors.slackUnmappedUser",
  ai_unavailable: "serverErrors.slackAiUnavailable",
  processing_failed: "serverErrors.slackProcessingFailed",
  slack_auth: "serverErrors.slackAuth",
  slack_permissions: "serverErrors.slackPermissions",
  slack_unavailable: "serverErrors.slackUnavailable",
  slack_api_failed: "serverErrors.slackApiFailed",
  area_disabled: "serverErrors.slackAreaDisabled",
  events_rate_limited: "serverErrors.slackRateLimited",
  body_too_large: "serverErrors.slackBodyTooLarge",
} as const;

export async function readSlackHealth(
  db: Db,
  language: Language,
): Promise<SlackHealth> {
  const configured = !!(
    process.env.SLACK_BOT_TOKEN && process.env.SLACK_SIGNING_SECRET
  );
  const receipt = sql<SlackReceipt>`${slackJob.state}->'slackReceipt'`;
  const workspace = sql<string | null>`${receipt}->>'workspace'`;
  const [lastWorkspace] = await db
    .select({ workspace })
    .from(slackJob)
    .where(sql`${workspace} is not null`)
    .orderBy(desc(slackJob.createdAt))
    .limit(1);
  const team = process.env.SLACK_TEAM_ID || lastWorkspace?.workspace || null;
  const scope = team
    ? sql`(${workspace} = ${team} or ${workspace} is null)`
    : undefined;
  const replyAt = sql<string>`${slackJob.state}->>'slackReplyAt'`;
  const reason = sql<string>`${slackJob.state}->'slackProblem'->>'reason'`;
  const problemAt = sql<string>`${slackJob.state}->'slackProblem'->>'at'`;
  const [[event], [reply], [problem]] = await Promise.all([
    db
      .select({ at: slackJob.createdAt })
      .from(slackJob)
      .where(and(scope, sql`${receipt}->>'request' = 'events'`))
      .orderBy(desc(slackJob.createdAt))
      .limit(1),
    db
      .select({ at: replyAt })
      .from(slackJob)
      .where(and(scope, sql`${replyAt} is not null`))
      .orderBy(desc(replyAt))
      .limit(1),
    db
      .select({ receipt, reason, at: problemAt })
      .from(slackJob)
      .where(and(scope, sql`${problemAt} is not null`))
      .orderBy(desc(problemAt))
      .limit(1),
  ]);
  const key = problem
    ? adviceKeys[problem.reason as keyof typeof adviceKeys]
    : undefined;
  return {
    configured,
    workspace: configured ? team : null,
    lastEventAt: event?.at ?? null,
    lastReplyAt: reply?.at ?? null,
    lastProblem: problem
      ? {
          at: problem.at,
          request: problem.receipt.request,
          eventType: problem.receipt.eventType,
          reason: problem.reason,
          fields: problem.receipt.fields,
          eventFields: problem.receipt.eventFields,
          message: t(language, key ?? "serverErrors.slackUnexpected"),
        }
      : null,
  };
}
