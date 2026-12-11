import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { snippetsFrom } from "../agents/Connect";
import { isTranscriptFile, plainTranscript, titleFromFile } from "./transcript";

describe("transcript files", () => {
  it("accepts the four text formats only", () => {
    expect(isTranscriptFile("Weekly.VTT")).toBe(true);
    expect(isTranscriptFile("notes.md")).toBe(true);
    expect(isTranscriptFile("call.mp3")).toBe(false);
  });

  it("strips cues, timestamps and voice tags from subtitles", () => {
    const vtt = `WEBVTT

NOTE recorded

1
00:00:01.000 --> 00:00:04.000
<v Toni>Angebot bis Freitag?

2
00:00:04.500 --> 00:00:06.000
<v Jonas>Ja.

3
00:00:06.000 --> 00:00:07.000
<v Jonas>Ja.`;
    expect(plainTranscript("a.vtt", vtt)).toBe(
      "Toni: Angebot bis Freitag?\nJonas: Ja.",
    );
    const srt =
      "1\r\n00:00:01,000 --> 00:00:02,000\r\nHallo\r\n\r\n2\r\n00:00:02,000 --> 00:00:03,000\r\nTschüss";
    expect(plainTranscript("a.srt", srt)).toBe("Hallo\nTschüss");
    expect(plainTranscript("a.txt", "  bleibt  \n")).toBe("bleibt");
  });

  it("titles from file names", () => {
    expect(titleFromFile("Weekly_2026-12-07.vtt")).toBe("Weekly 2026-12-07");
    // source.ingest takes any title; a long file name stays whole.
    const long = `${Array(25).fill("Rückruf").join(" ")}.vtt`;
    expect(Array.from(titleFromFile(long))).toHaveLength(199);
  });
});

describe("connection snippets", () => {
  it("reads MCP URLs and the CLI line from setup.md", () => {
    const setup =
      "Other paths: https://z.example/setup/mcp.md\ninstall it with `curl -fsSL https://z.example/install.sh | sh && ~/.local/bin/zack connect --url https://z.example` or\nFor remote clients use Streamable HTTP at https://z.example/mcp. Use https://z.example/mcp/readonly for read-only access.";
    expect(snippetsFrom(setup).map((s) => s.value)).toEqual([
      "https://z.example/mcp",
      "https://z.example/mcp/readonly",
      "curl -fsSL https://z.example/install.sh | sh",
      "zack connect --url https://z.example",
    ]);
  });

  it("finds the skill install line in the served setup pages", () => {
    const setup = readFileSync(
      new URL("../../../../docs/setup/more.md", import.meta.url),
      "utf8",
    );
    expect(snippetsFrom(setup).map((s) => s.value)).toContain(
      "ZACK_URL=https://zack.example.test zack skills install",
    );
  });
});
