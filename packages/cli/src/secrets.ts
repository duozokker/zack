import { spawn } from "node:child_process";
import type { OpOutput } from "@zack/core";
import { type Credentials, invoke } from "./client.ts";
import { Usage } from "./commands.ts";
import { open, rm } from "./home-fs.ts";

export async function getCredential(credentials: Credentials, args: string[]) {
  const [ref, option, target, separator, ...command] = args;
  const file = option === "--file" && args.length === 3 && target !== "-";
  const environment =
    option === "--env" &&
    /^[A-Z_][A-Z0-9_]*$/.test(target ?? "") &&
    separator === "--" &&
    command.length > 0;
  if (!ref?.startsWith("secret://") || !target || (!file && !environment))
    throw new Usage(
      "Use zack secret get <ref> --file <new path> or --env <VAR> -- <command>.",
    );
  const output = file ? await open(target, "wx", 0o600) : undefined;
  try {
    const result = (await invoke(credentials, "secret.get", {
      ref,
    })) as OpOutput<"secret.get">;
    if (!("value" in result) || typeof result.value !== "string")
      throw new Error("The server did not deliver this credential.");
    if (output) {
      await output.writeFile(result.value, "utf8");
      await output.close();
      console.log("Credential saved to the private file.");
      return;
    }
    if (result.value.includes("\0"))
      throw new Usage(
        "A credential containing NUL cannot be delivered through the environment.",
      );
    // Both synchronous spawn validation and asynchronous OS errors may contain private inputs.
    try {
      process.exitCode = await new Promise<number>((resolve, reject) => {
        const child = spawn(command[0], command.slice(1), {
          env: { ...process.env, [target]: result.value },
          stdio: "inherit",
          shell: false,
        });
        child.once("error", reject);
        child.once("exit", (code) => resolve(code ?? 1));
      });
    } catch {
      throw new Error("Could not launch the command for credential delivery.");
    }
  } catch (error) {
    if (output) {
      await output.close().catch(() => undefined);
      await rm(target, { force: true });
    }
    throw error;
  }
}
