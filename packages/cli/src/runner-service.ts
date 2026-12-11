import { execFile } from "node:child_process";
import { readFile, stat } from "node:fs/promises";
import { homedir, userInfo } from "node:os";
import { dirname, join, resolve } from "node:path";
import { promisify } from "node:util";
import {
  getCredentials,
  invoke,
  profile,
  readJson,
  saveJson,
} from "./client.ts";
import { Usage } from "./commands.ts";
import { withConnectLock } from "./connect-ledger.ts";
import { desktopChecks, desktopPausedPath } from "./desktop-runner.ts";
import { mkdir, rm, writeFile } from "./home-fs.ts";
import type { RunnerStatus } from "./managed-runner.ts";
import { runnerConfig, serviceStatePath, workerHome } from "./worker-config.ts";

const exec = promisify(execFile);
const label = () => `com.zack.runner.${profile()}`;
const unit = () => `zack-runner-${profile()}.service`;
const receiptPath = () => join(workerHome(), "service.json");
const systemdDirectory = () => join(homedir(), ".config", "systemd", "user");
const plistPath = () =>
  join(homedir(), "Library", "LaunchAgents", `${label()}.plist`);
const taskName = () => `Zack Runner ${userInfo().username} ${profile()}`;
const shell = (value: string) => `'${value.replaceAll("'", "''")}'`;
const xml = (value: string) =>
  value.replace(
    /[&<>"']/g,
    (char) =>
      ({
        "&": "&amp;",
        "<": "&lt;",
        ">": "&gt;",
        '"': "&quot;",
        "'": "&apos;",
      })[char] ?? char,
  );
const systemd = (value: string) => JSON.stringify(value.replaceAll("%", "%%"));
const environment = (): Record<string, string> =>
  Object.fromEntries(
    [
      "PATH",
      "XDG_CONFIG_HOME",
      "XDG_STATE_HOME",
      "ZACK_RUNNER_CONFIG",
      "NODE_EXTRA_CA_CERTS",
    ]
      .flatMap((key) => (process.env[key] ? [[key, process.env[key]]] : []))
      .concat([["ZACK_PROFILE", profile()]]),
  );
const guiTarget = () => `gui/${process.getuid?.()}`;

function powerShell(program: string, signal?: AbortSignal) {
  return exec(
    "powershell.exe",
    [
      "-NoProfile",
      "-NonInteractive",
      "-EncodedCommand",
      Buffer.from(program, "utf16le").toString("base64"),
    ],
    { windowsHide: true, timeout: 30_000, signal },
  );
}

/** SSH shells can lack the runtime variable even while logind keeps the user's bus alive. */
export async function linuxServiceEnv(env = process.env) {
  if (env.DBUS_SESSION_BUS_ADDRESS || env.XDG_RUNTIME_DIR) return env;
  const uid = process.getuid?.();
  if (uid === undefined) return env;
  const runtime = `/run/user/${uid}`;
  const bus = await stat(join(runtime, "bus")).catch(() => undefined);
  return bus?.isSocket() && bus.uid === uid
    ? {
        ...env,
        XDG_RUNTIME_DIR: runtime,
        DBUS_SESSION_BUS_ADDRESS: `unix:path=${runtime}/bus`,
      }
    : env;
}

async function managerStatus(signal?: AbortSignal) {
  switch (process.platform) {
    case "linux": {
      const { stdout } = await exec(
        "systemctl",
        [
          "--user",
          "show",
          unit(),
          "--property=ActiveState,SubState,Result,MainPID",
          "--no-pager",
        ],
        { signal, env: await linuxServiceEnv() },
      );
      return stdout.trim().split("\n").join(", ");
    }
    case "darwin": {
      const { stdout } = await exec(
        "launchctl",
        ["print", `${guiTarget()}/${label()}`],
        { signal },
      );
      return stdout
        .split("\n")
        .map((line) => line.trim())
        .filter((line) => /^(?:state|pid|last exit code) = /.test(line))
        .join(", ");
    }
    case "win32": {
      const { stdout } = await powerShell(
        `
        $task = Get-ScheduledTask -TaskName ${shell(taskName())} -ErrorAction Stop
        $info = $task | Get-ScheduledTaskInfo
        Write-Output ("State=" + $task.State + ", LastTaskResult=" + $info.LastTaskResult)
      `,
        signal,
      );
      return stdout.trim();
    }
    default:
      return "No supported service manager.";
  }
}

export async function runnerInstalled() {
  return (await readJson(receiptPath()))?.installed === true;
}

export async function inspectRunner(signal?: AbortSignal) {
  const local: RunnerStatus | null = await readJson(serviceStatePath());
  const installed = await runnerInstalled();
  if (!installed && !local) return null;
  const manager = installed
    ? await managerStatus(signal).catch(
        () => "Service manager could not find the runner.",
      )
    : "Foreground";
  let running = false;
  try {
    if (local && Date.now() - Date.parse(local.seen) < 70_000) {
      process.kill(local.pid, 0);
      running = true;
    }
  } catch {
    // The last receipt remains available after the process has terminated.
  }
  return { installed, running, manager, local };
}

async function install(installedByConnect: boolean, signal?: AbortSignal) {
  const serviceEnv =
    process.platform === "linux" ? await linuxServiceEnv() : process.env;
  const command = (file: string, args: string[], timeout?: number) =>
    exec(file, args, { timeout, signal, env: serviceEnv });
  signal?.throwIfAborted();
  const env = environment();
  const config = await runnerConfig();
  const program = [
    process.execPath,
    resolve(process.argv[1]),
    "runner",
    "start",
  ];
  if (installedByConnect)
    await saveJson(receiptPath(), { installed: false, installedByConnect });
  let boot: string;
  switch (process.platform) {
    case "linux": {
      const dir = systemdDirectory();
      const content = [
        "[Unit]",
        "Description=Zack background runner",
        "[Service]",
        "Type=simple",
        "UMask=0077",
        "Restart=on-failure",
        "RestartSec=5",
        "KillMode=control-group",
        "TimeoutStopSec=10",
        ...Object.entries(env).map(
          ([key, value]) => `Environment=${systemd(`${key}=${value}`)}`,
        ),
        `ExecStart=:${program.map(systemd).join(" ")}`,
        "[Install]",
        "WantedBy=default.target",
        "",
      ].join("\n");
      const path = join(dir, unit());
      await mkdir(dir, { recursive: true });
      const previous = await readFile(path, "utf8").catch(() => "");
      if (content !== previous) {
        await writeFile(path, content, { mode: 0o600 });
        await command("systemctl", ["--user", "daemon-reload"]);
      }
      await command("systemctl", ["--user", "enable", "--now", unit()]);
      if (previous && content !== previous)
        await command("systemctl", ["--user", "restart", unit()]);
      const user = userInfo().username;
      const lingering = () =>
        command("loginctl", [
          "show-user",
          user,
          "--property=Linger",
          "--value",
        ]).then(
          ({ stdout }) => stdout.trim() === "yes",
          () => false,
        );
      if (!(await lingering()))
        await command(
          "loginctl",
          ["--no-ask-password", "enable-linger", user],
          5_000,
        ).catch(() => undefined);
      boot = (await lingering())
        ? "Boot and logout (linger enabled)"
        : "Login. Enable logout and boot with loginctl enable-linger for this user.";
      break;
    }
    case "darwin": {
      const path = plistPath();
      const target = guiTarget();
      const content = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>${xml(label())}</string>
<key>ProgramArguments</key><array>${program.map((arg) => `<string>${xml(arg)}</string>`).join("")}</array>
<key>EnvironmentVariables</key><dict>${Object.entries(env)
        .map(
          ([name, value]) =>
            `<key>${xml(name)}</key><string>${xml(value)}</string>`,
        )
        .join("")}</dict>
<key>WorkingDirectory</key><string>${xml(homedir())}</string>
<key>LimitLoadToSessionType</key><string>Aqua</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ThrottleInterval</key><integer>5</integer>
</dict></plist>\n`;
      await mkdir(dirname(path), { recursive: true });
      await command("launchctl", ["print", target]).catch(() => {
        throw new Usage(
          "Install the runner from a terminal in your logged-in macOS desktop session.",
        );
      });
      const previous = await readFile(path, "utf8").catch(() => "");
      const loaded = await command("launchctl", [
        "print",
        `${target}/${label()}`,
      ]).then(
        () => true,
        () => false,
      );
      if (content !== previous) await writeFile(path, content, { mode: 0o600 });
      if (loaded && content !== previous)
        await command("launchctl", ["bootout", `${target}/${label()}`]);
      if (!loaded || content !== previous)
        await command("launchctl", ["bootstrap", target, path]);
      await command("launchctl", ["kickstart", `${target}/${label()}`]);
      boot = "GUI login";
      break;
    }
    case "win32": {
      const command = `
        ${Object.entries(env)
          .map(([name, value]) => `$env:${name} = ${shell(value)}`)
          .join("\n")}
        & ${program.map(shell).join(" ")}
        exit $LASTEXITCODE
      `;
      const encoded = Buffer.from(command, "utf16le").toString("base64");
      await powerShell(
        `
        $ErrorActionPreference = 'Stop'
        $account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
        $name = ${shell(taskName())}
        $args = '-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand ${encoded}'
        $current = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        if (!$current -or $current.Actions.Arguments -ne $args) {
          if ($current.State -eq 'Running') { Stop-ScheduledTask -TaskName $name }
          $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $args
          $trigger = New-ScheduledTaskTrigger -AtLogOn -User $account
          $principal = New-ScheduledTaskPrincipal -UserId $account -LogonType Interactive -RunLevel Limited
          $settings = New-ScheduledTaskSettingsSet -RestartCount 255 -RestartInterval (New-TimeSpan -Minutes 1) -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
          Register-ScheduledTask -TaskName $name -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
        }
        if ($current.State -ne 'Running' -or $current.Actions.Arguments -ne $args) { Start-ScheduledTask -TaskName $name }
      `,
        signal,
      );
      boot = "Interactive login";
      break;
    }
    default:
      throw new Usage(
        "Install is supported on macOS, Linux and Windows. Use zack runner start elsewhere.",
      );
  }
  signal?.throwIfAborted();
  await saveJson(receiptPath(), { installed: true, boot, installedByConnect });
  const desktop =
    config.desktop &&
    (await desktopChecks(config.desktop, workerHome(), "en", signal));
  return {
    installed: true,
    boot,
    desktop: desktop?.map((check) => check.detail).join("\n"),
  };
}

async function remove() {
  switch (process.platform) {
    case "linux": {
      const env = await linuxServiceEnv();
      if (
        await readFile(join(systemdDirectory(), unit()), "utf8").catch(
          () => undefined,
        )
      ) {
        await exec("systemctl", ["--user", "disable", "--now", unit()], {
          env,
        });
        await rm(join(systemdDirectory(), unit()), { force: true });
        await exec("systemctl", ["--user", "daemon-reload"], { env });
      }
      break;
    }
    case "darwin":
      if (
        await exec("launchctl", ["print", `${guiTarget()}/${label()}`]).then(
          () => true,
          () => false,
        )
      )
        await exec("launchctl", ["bootout", `${guiTarget()}/${label()}`]);
      await rm(plistPath(), { force: true });
      break;
    case "win32":
      await powerShell(`
        $task = Get-ScheduledTask -TaskName ${shell(taskName())} -ErrorAction SilentlyContinue
        if ($task) {
          if ($task.State -eq 'Running') { $task | Stop-ScheduledTask }
          $task | Unregister-ScheduledTask -Confirm:$false
        }
      `);
      break;
  }
  await rm(receiptPath(), { force: true });
}

export async function removeConnectedRunner() {
  if (!(await readJson(receiptPath()))?.installedByConnect) return false;
  await remove();
  return true;
}

export async function manageRunner(
  action: string,
  saved?: { origin: string; signal?: AbortSignal; deadline?: number },
) {
  if (action === "desktop-stop" || action === "desktop-resume") {
    const path = desktopPausedPath(workerHome());
    if (action === "desktop-stop") {
      await mkdir(workerHome(), { recursive: true, mode: 0o700 });
      await writeFile(path, "", { mode: 0o600 });
      return { desktop: "Mac control is paused." };
    }
    await rm(path, { force: true });
    return {
      desktop: "Mac control will resume the next time the Mac is idle.",
    };
  }
  if (action === "status") return inspectRunner();
  if (action === "remove") {
    await withConnectLock(remove);
    return { installed: false };
  }
  if (action !== "install")
    throw new Usage("Use zack runner install, remove, status or start.");
  if (
    !saved &&
    (process.env.ZACK_TOKEN ||
      process.env.ZACK_TOKEN_FILE ||
      process.env.ZACK_URL)
  )
    throw new Usage(
      "Run zack login as the agent and unset ZACK_URL, ZACK_TOKEN and ZACK_TOKEN_FILE before installing a user service.",
    );
  const credentials = saved
    ? await getCredentials(saved.signal, null, saved.deadline)
    : await getCredentials();
  if (
    !credentials ||
    (saved && credentials.url !== saved.origin) ||
    (
      (await invoke({ ...credentials, signal: saved?.signal }, "me", {})) as {
        kind: string;
      }
    ).kind !== "agent"
  )
    throw new Usage(
      "Run zack login with the agent's credential before installing.",
    );
  const status = await inspectRunner(saved?.signal);
  // Disconnect is terminal for this worker ID. An explicit install enrolls it again.
  if (status?.local?.state === "disconnected")
    await rm(join(workerHome(), "id"), { force: true });
  return saved
    ? install(true, saved.signal)
    : withConnectLock(() => install(false));
}
