import { builtins } from "./builtins.ts";
import { getConfig, normalizeUrl } from "./client.ts";
import { Usage } from "./commands.ts";
import {
  assertHookPlatformSupported,
  formatSessionHookPlan,
  type HookApplyResult,
  type HookPlan,
  hookConfigPath,
  installSessionHooks,
  planSessionHooks,
  uninstallSessionHooks,
} from "./session-hooks.ts";
import {
  type BundledSkillSet,
  changeSkillSet,
  inspectSkillSet,
  listSkillSet,
  planSkillSet,
  type SkillSetClient,
  type SkillSetClientResult,
  skillSetClients,
} from "./skill-set.ts";

export type SkillsCommandOutput = {
  data: unknown;
  summary: string;
  next: string[];
  text: string;
  ok: boolean;
};

type ParsedSkillsArgs = {
  action: "install" | "update" | "uninstall" | "remove" | "list" | "doctor";
  clients: SkillSetClient[];
  all: boolean;
  only?: string[];
  hooks: boolean;
  dryRun: boolean;
};

export function parseSkillsArgs(rawArgs: readonly string[]): ParsedSkillsArgs {
  const args = rawArgs.filter((arg) => arg !== "--json");
  let action: ParsedSkillsArgs["action"] | undefined;
  const clients: SkillSetClient[] = [];
  const only: string[] = [];
  let all = false;
  let hooks = false;
  let dryRun = false;
  let listFlag = false;

  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (
      !action &&
      (arg === "install" ||
        arg === "update" ||
        arg === "uninstall" ||
        arg === "remove" ||
        arg === "list" ||
        arg === "doctor")
    ) {
      action = arg;
      continue;
    }
    if (arg === "--list") {
      listFlag = true;
      continue;
    }
    if (arg === "--all") {
      all = true;
      continue;
    }
    if (arg === "--hooks") {
      hooks = true;
      continue;
    }
    if (arg === "--dry-run") {
      dryRun = true;
      continue;
    }
    if (arg === "--client") {
      const value = args[i + 1];
      const matched = skillSetClients.find((name) => name === value);
      if (!matched) throw new Usage(`Use zack ${builtins.skills.usage}.`);
      if (!clients.includes(matched)) clients.push(matched);
      i += 1;
      continue;
    }
    if (arg === "--only") {
      const value = args[i + 1];
      if (!value || value.startsWith("-"))
        throw new Usage(`Use zack ${builtins.skills.usage}.`);
      for (const part of value.split(",")) {
        const trimmed = part.trim();
        if (!trimmed) throw new Usage(`Use zack ${builtins.skills.usage}.`);
        if (!only.includes(trimmed)) only.push(trimmed);
      }
      i += 1;
      continue;
    }
    throw new Usage(`Use zack ${builtins.skills.usage}.`);
  }

  if (listFlag) {
    if (only.length > 0 || all || hooks || dryRun)
      throw new Usage(`Use zack ${builtins.skills.usage}.`);
    action = "list";
  }
  if (!action) throw new Usage(`Use zack ${builtins.skills.usage}.`);
  if (all && only.length > 0)
    throw new Usage("Use either --all or --only, not both.");
  if (
    (action === "list" || action === "doctor") &&
    (only.length > 0 || all || hooks || dryRun)
  )
    throw new Usage(`Use zack ${builtins.skills.usage}.`);
  if ((action === "uninstall" || action === "remove") && all)
    throw new Usage(`Use zack ${builtins.skills.usage}.`);

  return {
    action,
    clients: clients.length > 0 ? clients : [...skillSetClients],
    all,
    only: only.length > 0 ? only : undefined,
    hooks,
    dryRun,
  };
}

function formatClientResult(row: SkillSetClientResult): string {
  const lines = [`${row.client}: ${row.state} · ${row.path}`];
  const counts: string[] = [];
  if (row.installed?.length) counts.push(`installed: ${row.installed.length}`);
  if (row.updated?.length) counts.push(`updated: ${row.updated.length}`);
  if (row.removed?.length) counts.push(`removed: ${row.removed.length}`);
  if (row.modified?.length)
    counts.push(`modified (kept): ${row.modified.length}`);
  if (counts.length) lines.push(`  ${counts.join(", ")}`);
  for (const file of row.modified ?? []) {
    lines.push(`  modified (kept): ${file}`);
  }
  if (row.error) lines.push(`  ${row.error}`);
  return lines.join("\n");
}

function formatHookResults(
  label: string,
  results: readonly HookApplyResult[],
): string[] {
  const lines = [label];
  for (const row of results) {
    lines.push(
      `  ${row.client}: ${row.state} · ${row.configPath}${row.error ? ` (${row.error})` : ""}`,
    );
  }
  return lines;
}

export async function runSkillsCommand(
  rawArgs: readonly string[],
  options: {
    json: boolean;
    onPlan?: (text: string) => void;
    platform?: NodeJS.Platform;
    bundle?: BundledSkillSet;
    checkServer?: boolean;
  },
): Promise<SkillsCommandOutput> {
  const parsed = parseSkillsArgs(rawArgs);
  const { url } = await getConfig();
  const origin = url ? normalizeUrl(url) : undefined;
  const platform = options.platform ?? process.platform;

  if (parsed.action === "list") {
    const listed = await listSkillSet(origin, parsed.clients, {
      bundle: options.bundle,
      checkServer: options.checkServer,
    });
    const base = listed.skills.filter((s) => s.default);
    const workflow = listed.skills.filter((s) => !s.default);
    const lines = [
      `Base skill (installed by default) · ${listed.version}`,
      ...base.map((s) => `  ${s.name} (${s.bytes} B) — ${s.description}`),
      `Optional workflow skills (${workflow.length}, opt-in via --all or --only <names>):`,
      ...workflow.map((s) => `  ${s.name} (${s.bytes} B) — ${s.description}`),
    ];
    if (listed.prompts.length > 0) {
      lines.push(
        `Starter prompts (${listed.prompts.length}, read via zack docs get prompt/<name>):`,
      );
      for (const prompt of listed.prompts) {
        lines.push(`  ${prompt.name} — ${prompt.title}`);
      }
    }
    if (listed.advisory) lines.push(`Note: ${listed.advisory}`);
    lines.push(
      `Clients: ${listed.clients.map(({ client, state }) => `${client}: ${state}`).join(", ")}`,
    );
    return {
      data: listed,
      summary: `${listed.skills.length} skills (1 default, ${workflow.length} opt-in), ${listed.prompts.length} starter prompts.`,
      next: ["zack skills install", "zack skills install --all"],
      text: lines.join("\n"),
      ok: true,
    };
  }

  if (parsed.action === "doctor") {
    const states = await inspectSkillSet(origin, parsed.clients, {
      bundle: options.bundle,
      checkServer: options.checkServer,
    });
    const advisory = states.find((row) => row.advisory)?.advisory;
    const issues = states.filter(
      ({ state }) => state === "outdated" || state === "unmanaged",
    );
    const installed = states.some(
      ({ state }) => state === "current" || state === "modified",
    );
    const lines = [
      ...states.map(({ client, state }) => `${client}: ${state}`),
      ...(advisory ? [`Note: ${advisory}`] : []),
    ];
    return {
      data: { clients: states, ...(advisory ? { advisory } : {}) },
      summary:
        installed && !issues.length
          ? "Zack skills are current."
          : "Zack skills need attention.",
      next: [issues.length ? "zack skills update" : "zack skills install"],
      text: lines.join("\n"),
      ok: issues.length === 0,
    };
  }

  // Validate platform for --hooks before touching any files.
  if (parsed.hooks) {
    assertHookPlatformSupported(platform);
  }

  if (parsed.dryRun) {
    const skillPlan = await planSkillSet(parsed.action, parsed.clients, {
      all: parsed.all,
      only: parsed.only,
      bundle: options.bundle,
      checkServer: false,
    });
    const hookPlan =
      parsed.hooks &&
      (parsed.action === "install" || parsed.action === "update")
        ? await planSessionHooks(parsed.clients, { platform })
        : undefined;
    const lines = [
      "Dry run (no files modified):",
      ...skillPlan.map(
        (row) =>
          `  ${row.client}: ${row.action} [${row.skills.join(", ") || "none"}] · ${row.path}`,
      ),
      ...(hookPlan ? [formatSessionHookPlan(hookPlan)] : []),
    ];
    return {
      data: {
        dryRun: true,
        skills: skillPlan,
        ...(hookPlan ? { hooks: hookPlan } : {}),
      },
      summary: "Zack skill dry-run plan.",
      next: [
        parsed.hooks ? "zack skills install --hooks" : "zack skills install",
      ],
      text: lines.join("\n"),
      ok: true,
    };
  }

  let hookPlan: HookPlan | undefined;
  if (
    parsed.hooks &&
    (parsed.action === "install" || parsed.action === "update")
  ) {
    hookPlan = await planSessionHooks(parsed.clients, { platform });
    if (!options.json && options.onPlan) {
      options.onPlan(formatSessionHookPlan(hookPlan));
    }
  }

  const skillResults = await changeSkillSet(
    parsed.action,
    origin,
    parsed.clients,
    {
      all: parsed.all,
      only: parsed.only,
      bundle: options.bundle,
      checkServer: options.checkServer,
    },
  );

  let hookOutcome:
    | {
        plan?: HookPlan;
        scriptPath?: string;
        scriptRemoved?: boolean;
        scriptModified?: boolean;
        results: HookApplyResult[];
      }
    | undefined;

  if (parsed.action === "install" || parsed.action === "update") {
    if (parsed.hooks) {
      const succeeded = skillResults
        .filter((row) => row.state !== "failed")
        .map((row) => row.client);
      const skipped: HookApplyResult[] = skillResults
        .filter((row) => row.state === "failed")
        .map((row) => ({
          client: row.client,
          configPath: hookConfigPath(row.client),
          state: "skipped",
          error: "Skipped because skill installation failed for this client.",
        }));
      if (succeeded.length > 0) {
        const installed = await installSessionHooks(succeeded, { platform });
        hookOutcome = {
          plan: hookPlan,
          scriptPath: installed.scriptPath,
          scriptModified: installed.scriptModified,
          results: [...installed.results, ...skipped],
        };
      } else {
        hookOutcome = { plan: hookPlan, results: skipped };
      }
    }
  } else if ((!parsed.only || parsed.hooks) && platform !== "win32") {
    const succeeded = skillResults
      .filter((row) => row.state !== "failed")
      .map((row) => row.client);
    const skipped: HookApplyResult[] = skillResults
      .filter((row) => row.state === "failed")
      .map((row) => ({
        client: row.client,
        configPath: hookConfigPath(row.client),
        state: "skipped",
        error: "Skipped because skill removal failed for this client.",
      }));
    if (succeeded.length > 0) {
      const removed = await uninstallSessionHooks(succeeded, { platform });
      hookOutcome = {
        scriptRemoved: removed.scriptRemoved,
        scriptModified: removed.scriptModified,
        results: [...removed.results, ...skipped],
      };
    } else if (skipped.length > 0) {
      hookOutcome = { results: skipped };
    }
  }

  const failed =
    skillResults.some(({ state }) => state === "failed") ||
    (hookOutcome?.results.some(({ state }) => state === "failed") ?? false);

  const advisory = skillResults.find((row) => row.advisory)?.advisory;
  const textLines = skillResults.map(formatClientResult);
  if (advisory) textLines.push(`Note: ${advisory}`);
  if (hookOutcome) {
    const label =
      parsed.action === "install" || parsed.action === "update"
        ? `Session-start hooks${hookOutcome.scriptPath ? ` (script: ${hookOutcome.scriptPath}${hookOutcome.scriptModified ? ", local script preserved" : ""})` : ""}:`
        : `Session-start hooks${hookOutcome.scriptRemoved ? " (script removed)" : hookOutcome.scriptModified ? " (local script preserved)" : ""}:`;
    textLines.push(...formatHookResults(label, hookOutcome.results));
  }

  return {
    data: hookOutcome
      ? {
          skills: skillResults,
          hooks: hookOutcome,
          ...(advisory ? { advisory } : {}),
        }
      : skillResults,
    summary: "Zack skill status.",
    next: ["zack skills doctor"],
    text: textLines.join("\n"),
    ok: !failed,
  };
}
