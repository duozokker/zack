import { spawn } from "node:child_process";

/**
 * The OS credential store, when one is usable: macOS Keychain (`security`)
 * or libsecret (`secret-tool`). Secrets go through stdin, never argv, so they
 * do not show up in the process list. Returns null when no store works; the
 * caller then keeps the secret in its 0600 profile file.
 */
const service = "zack-cli";

function run(
  command: string,
  args: string[],
  input?: string,
  signal?: AbortSignal,
) {
  return new Promise<{ code: number; out: string } | null>((resolve) => {
    let child: ReturnType<typeof spawn>;
    try {
      child = spawn(command, args, {
        stdio: ["pipe", "pipe", "ignore"],
        signal,
      });
    } catch {
      resolve(null);
      return;
    }
    let out = "";
    child.stdout?.on("data", (chunk) => {
      out += chunk;
    });
    child.on("error", () => resolve(null));
    child.on("close", (code) => resolve({ code: code ?? 1, out }));
    child.stdin?.on("error", () => resolve(null));
    child.stdin?.end(input ?? "");
  });
}

const quote = (value: string) => `"${value.replace(/["\\]/g, "\\$&")}"`;

export async function keychainSet(
  account: string,
  secret: string,
  signal?: AbortSignal,
) {
  if (process.env.ZACK_KEYCHAIN === "off") return false;
  if (process.platform === "darwin") {
    // `security -i` reads its command from stdin, keeping the secret off argv.
    const result = await run(
      "security",
      ["-i"],
      `add-generic-password -U -s ${quote(service)} -a ${quote(account)} -w ${quote(secret)}\n`,
      signal,
    );
    return result?.code === 0;
  }
  if (process.platform === "linux" && process.env.DBUS_SESSION_BUS_ADDRESS) {
    const result = await run(
      "secret-tool",
      ["store", "--label=Zack CLI", "service", service, "account", account],
      secret,
      signal,
    );
    return result?.code === 0;
  }
  return false;
}

export async function keychainGet(account: string, signal?: AbortSignal) {
  if (process.platform === "darwin") {
    const result = await run(
      "security",
      ["find-generic-password", "-s", service, "-a", account, "-w"],
      undefined,
      signal,
    );
    return result?.code === 0 ? result.out.replace(/\n$/, "") : null;
  }
  if (process.platform === "linux") {
    const result = await run(
      "secret-tool",
      ["lookup", "service", service, "account", account],
      undefined,
      signal,
    );
    return result?.code === 0 && result.out ? result.out : null;
  }
  return null;
}

export async function keychainDelete(account: string) {
  if (process.platform === "darwin")
    await run("security", [
      "delete-generic-password",
      "-s",
      service,
      "-a",
      account,
    ]);
  else if (process.platform === "linux")
    await run("secret-tool", ["clear", "service", service, "account", account]);
}
