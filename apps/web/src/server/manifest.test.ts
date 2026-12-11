import { describe, expect, it } from "vitest";
import { webManifestResponse } from "./manifest.server";

describe("dynamic web manifest", () => {
  it("serves English metadata and shortcuts for English viewers", async () => {
    const response = await webManifestResponse(
      new Request("https://zack.example/manifest.webmanifest?lang=en"),
    );
    expect(response.headers.get("content-type")).toContain(
      "application/manifest+json",
    );
    const body = await response.json();
    expect(body.lang).toBe("en");
    expect(body.description).toBe(
      "Tasks and knowledge for people and their agents.",
    );
    expect(body.shortcuts.map((s: { name: string }) => s.name)).toEqual([
      "Today",
      "Inbox",
    ]);
  });

  it("serves German metadata and shortcuts for German viewers", async () => {
    const response = await webManifestResponse(
      new Request("https://zack.example/manifest.webmanifest", {
        headers: { "accept-language": "de-DE,de;q=0.9" },
      }),
    );
    const body = await response.json();
    expect(body.lang).toBe("de");
    expect(body.description).toBe(
      "Aufgaben und Wissen für Menschen und ihre Agents.",
    );
    expect(body.shortcuts.map((s: { name: string }) => s.name)).toEqual([
      "Heute",
      "Inbox",
    ]);
  });
});
