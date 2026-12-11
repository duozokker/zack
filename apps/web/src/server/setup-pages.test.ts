import { readBundledDoc } from "@zack/core";
import { afterAll, beforeAll, expect, it, vi } from "vitest";

beforeAll(() => vi.stubEnv("BETTER_AUTH_URL", "https://zack.example.org"));
afterAll(() => vi.unstubAllEnvs());
const request = (path: string) =>
  new Request(`https://zack.example.org${path}`);

it("keeps the setup text every agent reads to 4 KB with only the shell path", () => {
  const setup = readBundledDoc("setup");
  expect(Buffer.byteLength(setup)).toBeLessThanOrEqual(4096);
  expect(setup).toContain("zack connect --url https://zack.example.test");
  // The other paths are links, not text.
  expect(setup).not.toContain("device_code");
  expect(setup).not.toContain("claude mcp add");
  for (const page of ["mcp", "chat", "http", "more"])
    expect(setup).toContain(`https://zack.example.test/setup/${page}.md`);
});

it("serves each setup path under its own URL with this server's origin", async () => {
  const { setupPage } = await import("./http.server");
  for (const page of ["mcp", "chat", "http", "more"]) {
    const response = await setupPage(
      request(`/setup/${page}.md`),
      `${page}.md`,
    );
    expect(response.status).toBe(200);
    const text = await response.text();
    expect(text).toContain("https://zack.example.org");
    expect(text).not.toContain("zack.example.test");
  }
  expect((await setupPage(request("/setup/x.md"), "x.md")).status).toBe(404);
  expect(
    (await setupPage(request("/setup/..%2Fsetup.md"), "../setup.md")).status,
  ).toBe(404);
});

it("serves the Slack manifest the Slack guide points at, filled in", async () => {
  const { slackManifest } = await import("./http.server");
  const text = await (
    await slackManifest(request("/slack-manifest.yaml"))
  ).text();
  expect(text).toContain("zack.example.org");
  expect(text).not.toContain("zack.example.com");
});
