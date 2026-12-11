import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it } from "vitest";
import { fetchClockify } from "../src/clockify.ts";

it("resumes cached Clockify pages, respects Retry-After and skips hydrated task requests", async () => {
  const directory = await mkdtemp(join(tmpdir(), "zack-clockify-"));
  const calls: string[] = [];
  let throttled = false;
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? "/", "http://localhost");
    calls.push(url.pathname);
    if (request.headers["x-api-key"] !== "fake-key") {
      response.writeHead(401).end();
      return;
    }
    const root = "/api/v1";
    const workspace = `${root}/workspaces/example`;
    const routes: Record<string, unknown> = {
      [`${root}/user`]: { id: "person" },
      [`${root}/workspaces`]: [{ id: "example" }],
      [`${workspace}/users`]: [{ id: "person" }],
      [`${workspace}/projects`]: [
        { id: "p", tasks: [{ id: "t", name: "Setup" }] },
      ],
      [`${workspace}/clients`]: [],
      [`${workspace}/tags`]: [],
    };
    if (url.pathname === `${workspace}/user/person/time-entries`) {
      if (!throttled) {
        throttled = true;
        response.writeHead(429, { "Retry-After": "0" }).end();
        return;
      }
      const page = Number(url.searchParams.get("page"));
      response
        .writeHead(200, { "Last-Page": "2" })
        .end(
          JSON.stringify([
            { id: `entry-${page}`, projectId: "p", taskId: "t" },
          ]),
        );
      return;
    }
    const data = routes[url.pathname];
    if (data === undefined) response.writeHead(404).end();
    else response.writeHead(200).end(JSON.stringify(data));
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  try {
    const waits: number[] = [];
    const opts = {
      directory,
      key: "fake-key",
      base: `http://127.0.0.1:${(server.address() as AddressInfo).port}/api/v1`,
      report: () => undefined,
      wait: async (ms: number) => {
        waits.push(ms);
      },
    };
    expect(await fetchClockify(opts)).toEqual({
      requests: 9,
      reused: 0,
      workspaces: 1,
    });
    expect(waits).toEqual([0]);
    expect(calls.some((path) => path.endsWith("/tasks"))).toBe(false);
    expect(
      JSON.parse(
        await readFile(
          join(directory, "example-entries-person-page-2.json"),
          "utf8",
        ),
      ),
    ).toMatchObject([{ id: "entry-2" }]);
    expect(await fetchClockify(opts)).toEqual({
      requests: 0,
      reused: 8,
      workspaces: 1,
    });
  } finally {
    server.close();
    await rm(directory, { recursive: true, force: true });
  }
});
