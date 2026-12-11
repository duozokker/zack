import { execFile } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { manifest } from "@zack/core";
import { expect, it } from "vitest";

it("prints one private receipt after the task summary for update, status and block", async () => {
  const home = await mkdtemp(join(tmpdir(), "zack-cli-receipt-"));
  const requestId = "d522325a-4850-45ae-ba8c-47adb0968f52";
  const message = "Text recorded privately on the hand-over request.";
  const title = "Check the index";
  const server = createServer((req, res) => {
    res.setHeader("Content-Type", "application/json");
    res.end(
      JSON.stringify({
        ok: true,
        data:
          req.url === "/api/v1/ops"
            ? manifest.filter(({ name }) =>
                ["task.update", "task.status", "task.block"].includes(name),
              )
            : {
                num: 23,
                title,
                status: "doing",
                blocker: "Waiting for review.",
                recordedPrivately: { requestId, message },
              },
      }),
    );
  });

  try {
    await new Promise<void>((resolve) =>
      server.listen(0, "127.0.0.1", resolve),
    );
    const address = server.address();
    if (!address || typeof address === "string")
      throw new Error("Missing CLI fixture address.");
    const env = {
      PATH: process.env.PATH,
      HOME: home,
      XDG_CONFIG_HOME: home,
      ZACK_URL: `http://127.0.0.1:${address.port}`,
      ZACK_TOKEN: "zk_cli-fixture",
    };
    const main = fileURLToPath(new URL("./main.ts", import.meta.url));

    for (const [action, fields] of [
      ["update", { body: "Index notes." }],
      ["status", { status: "done", note: "Index checked." }],
      ["block", { text: "The test is pending." }],
    ] as const) {
      const { stdout } = await promisify(execFile)(
        "bun",
        [
          "--no-env-file",
          main,
          "task",
          action,
          "--input",
          JSON.stringify({ id: 23, ...fields }),
        ],
        { env, timeout: 5000 },
      );
      const lines = stdout.trim().split("\n");
      expect(lines[0], action).toContain(`Z-23`);
      expect(lines[0], action).toContain(title);
      expect(
        lines.filter((line) => line.includes(message)),
        action,
      ).toEqual([`${message} (${requestId})`]);
      expect(lines.at(-1), action).toBe(`${message} (${requestId})`);
    }
  } finally {
    server.closeAllConnections();
    await new Promise<void>((resolve) => server.close(() => resolve()));
    await rm(home, { recursive: true, force: true });
  }
});
