import { expect, it } from "vitest";
import { bridgeCredentials, type Credentials } from "./client.ts";

const jwt = (claims: object) =>
  `e30.${Buffer.from(JSON.stringify(claims)).toString("base64url")}.sig`;
const origin = "https://zack.example.test";
const start: Credentials = {
  url: origin,
  token: jwt({ zcn: "connection-1", exp: 1 }),
  cacheKey: "default:client-1",
};

it("keeps a running MCP bridge on the server and connection it started with", async () => {
  const refreshed = { ...start, token: jwt({ zcn: "connection-1", exp: 2 }) };
  expect(await bridgeCredentials(start, async () => refreshed)()).toBe(
    refreshed,
  );
  for (const changed of [
    { ...start, url: "https://other.example.test" },
    { ...start, token: jwt({ zcn: "connection-2", exp: 2 }) },
    { url: origin, token: "zk_other" },
    null,
  ])
    await expect(
      bridgeCredentials(start, async () => changed)(),
    ).rejects.toMatchObject({ code: "unauthorized" });
  const classic = { url: origin, token: "zk_one" };
  expect(await bridgeCredentials(classic, async () => classic)()).toBe(classic);
});
