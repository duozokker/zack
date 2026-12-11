import { expect, it } from "vitest";
import {
  consoleUnlocked,
  desktopHarnesses,
  desktopPermissions,
} from "./desktop-runner.ts";
import { parseHarnesses } from "./harness.ts";

it("reports each missing Bridge permission without trusting an unknown response", () => {
  const permissions = (screen: boolean, access: boolean, input: boolean) =>
    JSON.stringify({
      data: {
        permissions: [
          { name: "Screen Recording", isGranted: screen },
          { name: "Accessibility", isGranted: access },
          { name: "Event Synthesizing", isGranted: input },
        ],
      },
    });
  expect(
    desktopPermissions(permissions(false, true, false), "en").map(
      (item) => item.detail,
    ),
  ).toEqual([
    expect.stringContaining("Screen Recording"),
    expect.stringContaining("event-synthesizing"),
  ]);
  expect(desktopPermissions(permissions(true, true, true), "en")).toEqual([]);
  expect(desktopPermissions("{}", "en")[0].ok).toBe(false);
});

it("generates separate opt-in Bridge harnesses with no foreground flags", () => {
  const harnesses = desktopHarnesses({
    peekaboo: "/fixture/peekaboo",
    bridgeSocket: "/fixture/bridge.sock",
    idleSeconds: 60,
  });
  for (const harness of Object.values(harnesses)) {
    expect(harness.desktop).toBe(true);
    expect(harness.capabilities).toEqual(["computer-use", "signed-in-browser"]);
    for (const args of [harness.start, harness.resume]) {
      expect(args?.join(" ")).toContain("--bridge-socket");
      expect(args?.join(" ")).not.toContain("--allow-foreground");
    }
  }
  expect(() =>
    parseHarnesses({
      fixture: { command: "node", start: [], capabilities: ["computer-use"] },
    }),
  ).toThrow();
});

it.each([
  ['"IOConsoleUsers" = ({"kCGSSessionOnConsoleKey"=Yes})', true],
  ['"IOConsoleUsers" = ({"CGSSessionScreenIsLocked"=Yes})', false],
  ['"IOConsoleUsers" = ()\n"IOConsoleLocked" = Yes', false],
  ["", false],
])("checks lock status in the console registry (%s)", (registry, unlocked) => {
  expect(consoleUnlocked(registry)).toBe(unlocked);
});
