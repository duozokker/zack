import { createHash, randomUUID } from "node:crypto";
import { once } from "node:events";
import { createConnection, createServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readJson, saveJson } from "./client.ts";
import { mkdtemp, rm } from "./home-fs.ts";
import { workerHome } from "./worker-config.ts";

const addressFile = (id: string) =>
  join(
    workerHome(),
    "interactive",
    createHash("sha256").update(id).digest("hex"),
  );
export async function claudeWakeHook(id: string) {
  const previous = await liveClaude(id, AbortSignal.timeout(1000));
  previous?.end();
  const dir = await mkdtemp(join(tmpdir(), "zack-cw-"));
  const path =
    process.platform === "win32"
      ? "\\\\.\\pipe\\zack-" + randomUUID()
      : join(dir, "in");
  const server = createServer({ allowHalfOpen: true });
  try {
    server.listen(path);
    await once(server, "listening");
    const incoming = new Promise<Socket>((resolve) =>
      server.once("connection", resolve),
    );
    await saveJson(addressFile(id), { path });
    const socket = await incoming;
    server.close();
    socket.setTimeout(5000, () => socket.destroy());
    socket.setEncoding("utf8");
    let message = "";
    for await (const chunk of socket) {
      message += chunk;
      if (message.length > 65536) throw new Error("Oversized wake");
    }
    if (message) {
      await new Promise<void>((resolve, reject) =>
        process.stderr.write(message, (e) => (e ? reject(e) : resolve())),
      );
      process.exitCode = 2;
      socket.end("accepted");
    } else socket.end();
  } finally {
    if (server.listening) server.close();
    await rm(dir, { recursive: true, force: true });
  }
}

export async function liveClaude(id: string, signal: AbortSignal) {
  const record: { path: string } | null = await readJson(addressFile(id));
  if (!record) return;
  const socket = createConnection(record.path);
  try {
    await once(socket, "connect", { signal });
    return socket;
  } catch {
    socket.destroy();
    return;
  }
}
