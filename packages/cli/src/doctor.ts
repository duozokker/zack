import type { OpOutput } from "@zack/core";
import { wakeModeText } from "@zack/core/access";
import { versionLabel } from "@zack/core/version";
import {
  type Credentials,
  fetchApi,
  getConfig,
  getCredentials,
  invoke,
  normalizeUrl,
  RemoteError,
  refreshManifest,
} from "./client.ts";
import { detectHarnesses, reportHooks } from "./connect.ts";
import { inspectConnection } from "./connect-install.ts";
import { readConnectLedger } from "./connect-ledger.ts";
import { desktopChecks } from "./desktop-runner.ts";
import { embeddedVersion as zackVersion } from "./embedded.ts";
import { inspectRunner } from "./runner-service.ts";
import { inspectSkillSet } from "./skill-set.ts";
import { runnerConfig, workerHome } from "./worker-config.ts";

export function wakeLines(view: OpOutput<"session.list">) {
  return view.listenerMode
    ? [view.listenerMode]
    : (view.connections ?? []).map(
        (c) => `${c.client ?? c.id}: ${wakeModeText(c.wakeStatus)}`,
      );
}

export async function doctor() {
  const checks: {
    name: string;
    ok: boolean;
    detail: string;
    fix?: string;
    advisory?: boolean;
  }[] = [];
  let exit = 0;
  let actor: unknown = null;
  const add = (name: string, detail: string, code = 0, fix?: string) => {
    checks.push({ name, ok: code === 0, detail, fix });
    if (code && !exit) exit = code;
  };
  try {
    checks.push(...(await inspectConnection(await detectHarnesses())));
  } catch {
    checks.push({
      name: "connected harnesses",
      advisory: true,
      ok: false,
      detail: "Could not read the Zack setup ledger or harness settings.",
      fix: "Check config syntax and permissions, then rerun zack doctor.",
    });
  }
  const runner = await inspectRunner();
  if (runner) {
    const local = runner.local;
    checks.push({
      name: "runner",
      advisory: true,
      ok: runner.running && local?.state === "ready",
      detail: [
        runner.manager,
        local &&
          `${local.user} · ${local.agent ?? "agent pending"} · ${local.state} since process start ${local.since}`,
      ]
        .filter(Boolean)
        .join(" · "),
      fix: runner.running
        ? undefined
        : "Check the service manager and run zack runner install to start it.",
    });
    for (const problem of local?.updateProblems ?? []) {
      checks.push({
        name: "runner update",
        advisory: true,
        ok: false,
        detail: {
          insecure: "Automatic updates require HTTPS.",
          skill: "Could not update the Zack skill.",
          cli: "Could not update the Zack CLI automatically.",
        }[problem],
      });
    }
  } else {
    checks.push({
      name: "runner",
      advisory: true,
      ok: true,
      detail: "No background runner installed for this profile.",
    });
  }
  const setup = await runnerConfig().catch(() => undefined);
  if (setup?.desktop)
    for (const check of await desktopChecks(setup.desktop, workerHome(), "en"))
      checks.push({ ...check, name: "macOS desktop", advisory: true });
  const config = await getConfig();
  let url: string | undefined;
  try {
    url = config.url ? normalizeUrl(config.url) : undefined;
  } catch {
    // Report URL and credential failures independently below.
  }
  add(
    "config",
    url ?? "Zack URL missing or invalid.",
    url ? 0 : 2,
    url ? undefined : "Set ZACK_URL to the Zack app origin.",
  );
  let reachable = false;
  if (url) {
    try {
      const response = await fetchApi(url, "/api/health");
      reachable = response.ok && (await response.json()).data?.status === "ok";
    } catch {
      // The reachability check below carries the recovery step.
    }
    add(
      "api",
      reachable ? "Zack API reachable." : "Zack health check failed.",
      reachable ? 0 : 6,
      reachable
        ? undefined
        : "Open ZACK_URL in your browser and check that /api/health responds.",
    );
  }
  if (reachable && url) {
    try {
      const states = await inspectSkillSet(url);
      const advisory = states.find((row) => row.advisory)?.advisory;
      const issues = states.filter(
        ({ state }) => state === "outdated" || state === "unmanaged",
      );
      const current = states.some(
        ({ state }) => state === "current" || state === "modified",
      );
      checks.push({
        name: "skills",
        advisory: true,
        ok: current && !issues.length,
        detail: [
          states.map(({ client, state }) => `${client}: ${state}`).join(", "),
          ...(advisory ? [advisory] : []),
        ].join(" · "),
        fix: issues.some(({ state }) => state === "unmanaged")
          ? "Move conflicting skills or select a client with zack skills install --client <client>."
          : issues.length
            ? "Run zack skills update."
            : current
              ? undefined
              : "Run zack skills install.",
      });
    } catch {
      checks.push({
        name: "skills",
        advisory: true,
        ok: false,
        detail: "Zack skill bundle unavailable.",
        fix: "Check /skills/zack/manifest.json on the server.",
      });
    }
  }
  let credentials: Credentials | null = null;
  try {
    credentials = reachable ? await getCredentials() : null;
  } catch {
    // Reported as a missing credential below.
  }
  if (!config.token && !config.connected)
    add(
      "token",
      "Not connected.",
      3,
      "Run zack connect and send your human the approval link.",
    );
  else if (reachable && !credentials)
    add(
      "token",
      "This connection was disconnected or expired.",
      3,
      "Run zack connect and send your human the approval link.",
    );
  if (!reachable || !url || !credentials) {
    const retry = (await readConnectLedger().catch(() => null))?.refreshRetry;
    if (retry?.version === zackVersion && retry.attempts >= 3)
      checks.push({
        name: "wake mode",
        ok: false,
        advisory: true,
        detail: wakeModeText("refresh_failed"),
      });
    return { checks, actor, exit };
  }
  try {
    actor = await invoke(credentials, "me", {});
    const who = actor as OpOutput<"me">;
    add(
      "token",
      `${who.handle} (${who.kind}${who.connection ? `, connection: ${who.connection.access}` : ""})`,
    );
    await reportHooks(credentials, actor);
    const view = await invoke(credentials, "session.list", {});
    for (const detail of wakeLines(view as OpOutput<"session.list">))
      checks.push({ name: "wake mode", ok: true, advisory: true, detail });
  } catch (error) {
    const auth =
      error instanceof RemoteError &&
      ["unauthorized", "forbidden"].includes(error.code);
    add(
      "token",
      auth ? "Token rejected." : "Could not verify the token.",
      auth ? 3 : 6,
      auth
        ? "Run zack connect and send your human the approval link. Update ZACK_TOKEN if it is set."
        : "Check the Zack API and retry zack doctor.",
    );
    return { checks, actor, exit };
  }
  try {
    const { fresh, version, manifest } = await refreshManifest(credentials);
    add(
      "manifest",
      `${manifest.length} operations; cache ${fresh ? "current" : "refreshed"}.`,
    );
    const match = version === zackVersion;
    add(
      "version",
      match
        ? `CLI and server are both on ${versionLabel(zackVersion)}.`
        : version
          ? `CLI ${versionLabel(zackVersion)}, server ${versionLabel(version)}. They differ.`
          : `CLI ${versionLabel(zackVersion)}. The server did not supply a version.`,
      match ? 0 : 5,
      match
        ? undefined
        : version
          ? "Run zack update."
          : "Update the Zack server to a build that reports its version.",
    );
  } catch {
    add(
      "manifest",
      "Could not refresh the operation catalog.",
      6,
      "Check access to /api/v1/ops and retry zack doctor.",
    );
  }
  return { checks, actor, exit };
}
