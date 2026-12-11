import { and, eq, inArray, sql } from "drizzle-orm";
import { wakeModeText } from "../access.ts";
import {
  actor,
  agentConnection as c,
  oauthClient,
  worker as w,
} from "../db/schema.ts";
import type { OpContext } from "./define.ts";
import { workerTtl } from "./handoff-work.ts";
import { connectionAudience, liveConnection } from "./key-destinations.ts";

export async function connectionWakeStatus(ctx: OpContext, id?: string) {
  const cutoff = new Date(+ctx.now - workerTtl).toISOString();
  const rows = await ctx.db
    .select({
      id: c.id,
      worker: { state: w.state, version: w.version },
      client: oauthClient.name,
      software: oauthClient.softwareId,
      version: oauthClient.softwareVersion,
      hooks: c.hooks,
      enabled: sql<boolean>`${c.wakeEnabled} and ${actor.wakeEnabled}`,
    })
    .from(c)
    .innerJoin(actor, eq(actor.id, c.agentId))
    .innerJoin(oauthClient, eq(oauthClient.clientId, c.clientId))
    .leftJoin(
      w,
      and(
        eq(w.agentId, c.agentId),
        sql`${w.id}::text = ${c.hooks}->>'workerId'`,
        sql`(${w.state} = 'paused' or (${w.state} = 'ready' and ${w.lastSeen} > ${cutoff}))`,
      ),
    )
    .where(
      and(
        connectionAudience(ctx),
        liveConnection(ctx.now),
        id ? eq(c.id, id) : undefined,
        inArray(oauthClient.softwareId, ["zack-pair", "zack-cli"]),
      ),
    );
  return new Map(
    rows
      .filter(
        (row) =>
          row.software === "zack-cli" ||
          Object.keys(row.hooks).length ||
          (ctx.connectionId === row.id && ctx.via === "cli"),
      )
      .map((row) => {
        const { worker, hooks } = row;
        const { codex, resume = [], wakeCheck } = hooks;
        const otherReady =
          hooks["claude-code"] === "ready" ||
          resume.some((h) => hooks[h] === "ready");
        const observed = wakeCheck?.version ?? row.version ?? worker?.version;
        const ready = otherReady || codex === "ready";
        const outdated =
          !!ctx.distributionVersion &&
          !!observed &&
          observed !== "unknown" &&
          observed !== ctx.distributionVersion &&
          worker?.version !== ctx.distributionVersion;
        let reason = "active";
        if (!row.enabled || worker?.state === "paused") reason = "paused";
        else if (wakeCheck?.refreshFailed) reason = "refresh_failed";
        else if (outdated) reason = "cli_outdated";
        else if (!worker && !wakeCheck?.runnerExpected) reason = "listener";
        else if (!worker) reason = "runner_stopped";
        else if (!ready && codex === "review") reason = "hooks_untrusted";
        else if (!ready) reason = "hooks_missing";
        else if (wakeCheck?.daemon === false && !otherReady)
          reason = "codex_daemon_stopped";
        return [row.id, { client: row.client, reason }] as const;
      }),
  );
}

export async function wakeGuidance(ctx: OpContext) {
  const id = ctx.connectionId;
  if (!id) return;
  const route = (await connectionWakeStatus(ctx, id)).get(id);
  if (!route) return;
  const { reason } = route;
  const command =
    reason === "cli_outdated" && !ctx.cliVersion
      ? "Maintain this installation yourself: run `zack update` now."
      : reason === "runner_stopped"
        ? "Start this machine’s configured waker with `zack runner install`."
        : ["listener", "hooks_missing", "hooks_untrusted"].includes(reason)
          ? "Use zack wait for updates while idle."
          : "";
  return [wakeModeText(reason), command].filter(Boolean).join(" ");
}
