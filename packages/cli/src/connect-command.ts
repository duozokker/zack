import { formatResult } from "@zack/core/output";
import { docImportExample } from "@zack/core/rules";
import { formatDate, translator } from "@zack/i18n";
import { ProfileBusy, profile } from "./client.ts";
import {
  type connectFlags,
  finishConnect,
  login,
  PairingRefused,
  SetupSuperseded,
} from "./connect.ts";
import { manualText } from "./standing-block.ts";

const terminal = {
  expired:
    "The Zack approval link expired or is no longer available. Paste the setup prompt again for a new link.",
  superseded:
    "This Zack approval does not match the request saved in this profile. Use the link from a fresh setup, or choose another profile for a parallel connection.",
  interrupted:
    "Zack did not receive the approval response. To get a fresh approval link, ask the agent to start again with --new --wait 0.",
  declined: "The Zack connection was declined.",
};
function stopConnection(state: keyof typeof terminal, json: boolean) {
  const message = terminal[state];
  console.log(
    json
      ? JSON.stringify({
          ok: false,
          data: { state, tellHuman: message },
          summary: message,
          next: [],
        })
      : `${message} Tell your human once and stop.`,
  );
  process.exitCode = 2;
}

const finishTimeout = 24_000;

/**
 * `zack login` signs in; `zack connect` also sets up the CLI, skill and MCP
 * server for every harness found and ends with `prime`. Without a terminal
 * the first run prints the approval link and exits with code 10; the next
 * run waits for approval and prints the command to finish setup.
 */
export async function connectCommand(
  command: "login" | "connect",
  flags: ReturnType<typeof connectFlags>,
  json: boolean,
) {
  const tty = !!process.stdout.isTTY && !!process.stdin.isTTY;
  const budget = flags.finish
    ? {
        deadline: Date.now() + finishTimeout,
        signal: AbortSignal.timeout(finishTimeout),
      }
    : undefined;
  const finishCommand = (origin: string, code: string) =>
    `zack --profile ${profile()} ${command} --url "${origin}" --finish ${code}${flags.runner ? "" : " --no-runner"}`;
  const retrySetup = (error: unknown) => {
    if (
      !flags.url ||
      !flags.finish ||
      !(budget?.signal.aborted || error instanceof ProfileBusy)
    )
      return false;
    const next =
      finishCommand(flags.url, flags.finish) +
      (flags.start ? ` --start ${flags.start}` : "");
    const summary = "Zack saved the approval. Setup still needs time.";
    console.log(
      json
        ? JSON.stringify({
            ok: false,
            data: { state: "setup-pending" },
            summary,
            next: [next],
          })
        : `${summary} Run \`${next}\` again in this turn.`,
    );
    process.exitCode = 10;
    return true;
  };
  let result: Awaited<ReturnType<typeof login>>;
  try {
    result = await login({
      ...flags,
      budget,
      wait: flags.wait ?? (flags.resume ? 20 : tty ? 600 : 20),
      // A buffered shell must exit before its caller can show the link.
      printFirst: !tty && flags.wait === undefined,
      async onPending(pending, fresh) {
        if (tty && !json && fresh)
          process.stderr.write(
            `Open this link to approve the connection:\n  ${pending.verificationUri}\n`,
          );
      },
    });
  } catch (error) {
    if (retrySetup(error)) return;
    if (!(error instanceof PairingRefused)) throw error;
    // One sentence for the human; never a token prompt as a fallback.
    if (json)
      console.log(
        JSON.stringify({
          ok: false,
          data: { tellHuman: error.message },
          summary: "Not connected: the pairing code did not work.",
          next: [],
        }),
      );
    else
      console.log(`NOT CONNECTED. Tell your human exactly this sentence, then stop:

  ${error.message}

Do not ask for a token, password or code, and do not retry with the same link.`);
    process.exitCode = 2;
    return;
  }
  if (
    result.state === "expired" ||
    result.state === "declined" ||
    result.state === "superseded" ||
    result.state === "interrupted"
  ) {
    return stopConnection(result.state, json);
  }
  if (result.state === "pending") {
    const wait =
      flags.resume && flags.wait !== undefined ? ` --wait ${flags.wait}` : "";
    const followup = `zack --profile ${profile()} ${command} --url "${result.origin}" --resume ${result.code}${wait}${flags.runner ? "" : " --no-runner"}`;
    const message = flags.resume
      ? "Still waiting for Zack approval."
      : `Approve the connection in Zack: ${result.link}`;
    if (json)
      console.log(
        JSON.stringify({
          ok: false,
          data: { ...result, tellHuman: message },
          summary: message,
          next: [followup],
        }),
      );
    else if (flags.resume)
      console.log(
        `${message} ${flags.wait === 0 ? "After five seconds, run" : "Run"} \`${followup}\` again until approval or expiry.`,
      );
    else
      console.log(`${message}
Valid until ${formatDate("en", result.expiresAt, { hour: "2-digit", minute: "2-digit", timeZoneName: "short" })}.
Show the link in a progress message now, then run \`${followup}\` immediately. Continue in the same turn; browser approval is the only action your human needs to take.`);
    process.exitCode = 10;
    return;
  }
  if (result.state === "approved") {
    const followup = finishCommand(result.origin, result.code);
    const message = "Zack saved the browser approval.";
    console.log(
      json
        ? JSON.stringify({
            ok: true,
            data: result,
            summary: message,
            next: [followup],
          })
        : `${message} Run \`${followup}\` now to finish setup in this turn. If that command is interrupted, run it again.`,
    );
    process.exitCode = 10;
    return;
  }
  const { actor } = result;
  const t = translator(actor.recipientLanguage);
  const access = actor.connection?.access;
  if (command === "login" && result.already && flags.code) {
    const text = `Already connected to ${result.credentials.url} as @${actor.handle}${access ? ` (${access})` : ""}. Nothing to do; the code from the prompt stays unused.`;
    console.log(
      json
        ? JSON.stringify({
            ok: true,
            data: { url: result.credentials.url, agent: actor, already: true },
            summary: text,
            next: ["zack prime --since last"],
          })
        : `${text}\n\nTell your human: ${t("connect.already", { handle: actor.handle })}`,
    );
    return;
  }
  if (command === "login") {
    const text = `Connected to ${result.credentials.url} as @${actor.handle}${access ? ` (${access})` : ""}.`;
    console.log(
      json
        ? JSON.stringify({
            ok: true,
            data: { url: result.credentials.url, agent: actor },
            summary: text,
            next: ["zack prime --since last"],
          })
        : text,
    );
    return;
  }
  let report: Awaited<ReturnType<typeof finishConnect>>;
  try {
    report = await finishConnect(result, {
      start: flags.start,
      runner: flags.runner,
      approval: flags.finish,
      budget,
    });
  } catch (error) {
    if (error instanceof SetupSuperseded)
      return stopConnection("superseded", json);
    if (retrySetup(error)) return;
    throw error;
  }
  const accessLabel =
    access === "read" || access === "work" || access === "admin"
      ? t(`connect.${access}`)
      : access;
  const tell = t("connect.connected", {
    handle: report.agent.handle,
    access: accessLabel ? ` (${accessLabel})` : "",
    added: report.mcp.some(({ state }) => state === "added") ? "yes" : "no",
  });
  // Codex skips new hooks until the person trusts them; Zack cannot.
  const review =
    report.hooks.codex && report.hooks.codex.state !== "ready"
      ? t("connect.trustHooks")
      : undefined;
  if (json) {
    console.log(
      JSON.stringify({
        ok: true,
        data: { ...report, tellHuman: review ? `${tell} ${review}` : tell },
        summary: `Connected as @${report.agent.handle}.${review ? " Codex hooks not trusted yet." : ""}`,
        next: review
          ? [`Tell your human: ${review}`, "zack next"]
          : ["zack next"],
      }),
    );
    return;
  }
  const lines = [
    `${result.already ? "Already connected" : "Connected"} to ${report.url} as @${report.agent.handle}${access ? ` (${access})` : ""}.${
      profile() === "default"
        ? ""
        : ` Profile ${profile()}: the hooks, MCP server and runner use it; the sign-in already on this machine is unchanged.`
    }`,
    `CLI ${report.cli.version}${report.cli.note ? ` · ${report.cli.note}` : ""}`,
    ...(report.skills.length
      ? report.skills.map(
          (skill) =>
            `Skill ${skill.client}: ${skill.state} · ${skill.error ?? skill.path}`,
        )
      : ["Skill: no supported harness found."]),
    ...report.mcp.map(
      (entry) => `MCP ${entry.harness}: ${entry.state} · ${entry.detail}`,
    ),
    report.bridge.ok
      ? `Check: zack mcp answers with ${report.bridge.tools} tools.`
      : report.bridge.timedOut
        ? "Check deferred: run zack doctor to verify the MCP bridge."
        : `Check FAILED: zack mcp · ${report.bridge.detail}`,
    ...Object.entries(report.wakeDelivery ?? {})
      .filter(
        ([h]) =>
          h in report.hooks || (h === "t3" && process.env.T3CODE_THREAD_ID),
      )
      .map(([h, description]) => `Wake (${h}): ${description}`),
    `Runner: ${report.runner.state} · ${report.runner.detail}${
      report.runner.state === "skipped" || report.runner.state === "failed"
        ? " Leave it: set up no runner or service by hand and file no task for it; say so in your reply, and your human can run zack runner install later."
        : ""
    }`,
    `Can: ${report.capabilities.join(", ") || "nothing declared"} (add with --can "<text>"; your human edits it under Agents).`,
    "",
    `Tell your human: ${tell}`,
    "",
    ...(report.start
      ? [
          "",
          `--- Start here: ${report.start.label} ---`,
          report.start.result === null
            ? "Nothing open for you right now. Ask your human or check zack inbox list."
            : formatResult(report.start.op, report.start.result),
        ]
      : []),
    "",
    "--- What changed on this machine ---",
    ...(report.changes.length
      ? report.changes
      : ["No supported harness found."]),
    "Session brief up to 6 KB, prompt lookup local, checkpoint only when work signals warrant it.",
    "Undo with zack connect --remove. Use ZACK_HOOKS=off to silence hooks in one shell.",
    "",
    "--- Bring over what you already know ---",
    ...bringOver(report.memory, report.memoryOps),
    "",
    "--- zack prime ---",
    manualText(report.prime) ?? formatResult("prime", report.prime),
    ...(review ? ["", `Tell your human: ${review}`] : []),
  ];
  console.log(lines.join("\n"));
  if (
    (!report.bridge.ok && !report.bridge.timedOut) ||
    report.mcp.some(({ state }) => state === "failed")
  )
    process.exitCode = 1;
}

/** What the connect output says about local notes: which, and how they come over. */
export function bringOver(
  memory: { path: string; bytes: number; date: string }[],
  memoryOps: string[],
) {
  return memory.length
    ? [
        ...memory.map(
          ({ path, bytes, date }) =>
            `  ${JSON.stringify(path)} · ${bytes} bytes · ${date}`,
        ),
        "Read the relevant notes outside Zack's standing block. Bring over each fact, decision and working preference a teammate would need, item by item. A working preference of your person (how they want answers, how they work) is for their other agents too: it comes over. What stays here: private remarks, secrets and machine details; they do not hold back the rest.",
        memoryOps.includes("doc.import")
          ? `Search for each item's existing page, then send all items in one batch, one fact or preference per item: ${docImportExample()}`
          : memoryOps.includes("doc.remember")
            ? "Use zack doc remember for each item on its existing page."
            : ["search", "doc.get", "doc.update"].every((op) =>
                  memoryOps.includes(op),
                )
              ? "Search Zack first, then use zack doc get and zack doc update on the pages where the facts belong."
              : "Use the available wiki operations for the pages where the facts belong.",
        "Tell your person in one line what you brought over and what you left, and why.",
      ]
    : ["No local memory files found."];
}
