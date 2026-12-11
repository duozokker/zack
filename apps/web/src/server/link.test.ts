import { afterEach, expect, it, vi } from "vitest";
import { agentLink } from "./http.server";

vi.mock("../i18n/request", () => ({ requestLanguage: async () => "en" }));

afterEach(() => vi.unstubAllEnvs());
const get = (path: string, headers: Record<string, string> = {}) => {
  vi.stubEnv("BETTER_AUTH_URL", "https://zack.example.test");
  return agentLink(
    new Request(`https://zack.example.test${path}`, { headers }),
    path.split("/")[2],
  );
};

it("serves agents text by default and browsers the app", async () => {
  for (const headers of <Record<string, string>[]>[
    {},
    { accept: "*/*", "user-agent": "curl/8" },
    { accept: "text/markdown, text/html, */*" },
    { accept: "text/html", "user-agent": "Mozilla/5.0 Claude-User" },
  ]) {
    const response = await get("/a", headers);
    expect(response.headers.get("content-type")).toContain("text/plain");
    const text = await response.text();
    expect(text).toContain("zack connect --url https://zack.example.test");
    expect(text).toContain("Run the printed continuation");
    expect(text).toContain("run the printed `--finish` command");
    expect(text).not.toMatch(/zk_|Bearer [A-Za-z0-9]/);
  }
});

it("gives a browser, signed in or not, the same instructions and a way into the app", async () => {
  // Agents that drive a real browser (computer use) land here too.
  const browser = await get("/a/Z-12", {
    "sec-fetch-mode": "navigate",
    "sec-fetch-dest": "document",
    accept: "text/html",
  });
  expect(browser.status).toBe(200);
  expect(browser.headers.get("content-type")).toContain("text/html");
  expect(browser.headers.get("vary")).toContain("sec-fetch-mode");
  const page = await browser.text();
  expect(page).toContain(
    "zack connect --url https://zack.example.test --begin --wait 0 --start Z-12",
  );
  expect(page).toContain('href="https://zack.example.test/agents"');
  expect(page).not.toMatch(/<script/i);
});

it("carries a start and rejects unknown ones", async () => {
  expect(await (await get("/a/Z-12")).text()).toContain("--start Z-12");
  expect((await get("/a/whatever")).status).toBe(404);
});
