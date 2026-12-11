import { afterEach, describe, expect, it } from "bun:test";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  checkScript,
  defineVideo,
  localize,
  planTimeline,
  textIn,
  type VideoScript,
} from "./lib/script.ts";
import { loadSoundPalette, resolveCueEvents } from "./lib/sound.ts";
import {
  cacheFile,
  cacheKey,
  narrate,
  openRouterKey,
  openRouterTts,
  voiceFor,
} from "./lib/voice.ts";

const sample = defineVideo({
  id: "sample",
  title: "Sample",
  scenes: [
    { id: "a", html: "title", sec: 2, words: "One." },
    { id: "b", app: "wiki", sec: 3, say: "A line." },
    { id: "c", html: "endcard", sec: 2 },
  ],
});

describe("planTimeline", () => {
  it("lays scenes end to end at their planned length without narration", () => {
    const plan = planTimeline(sample);
    expect(plan.scenes.map((s) => [s.start, s.sec])).toEqual([
      [0, 2],
      [2, 3],
      [5, 2],
    ]);
    expect(plan.total).toBe(7);
    expect(plan.scenes[1].voiceAt).toBeUndefined();
  });

  it("stretches a scene whose narration needs more room and starts the voice after a short lead", () => {
    const plan = planTimeline(sample, new Map([["b", 4]]));
    expect(plan.scenes[1].sec).toBeCloseTo(4.6);
    expect(plan.scenes[1].voiceAt).toBeCloseTo(2.25);
    expect(plan.scenes[2].start).toBeCloseTo(6.6);
  });
});

describe("languages", () => {
  it("picks the language's text inside scene data", () => {
    const data = { title: "x", lines: [{ text: { en: "Hi", de: "Hallo" } }] };
    expect(localize(data, "de")).toEqual({
      title: "x",
      lines: [{ text: "Hallo" }],
    });
    expect(textIn({ en: "a", de: "b" }, "en")).toBe("a");
  });

  it("skips waiting shots when planning a render", () => {
    const script = defineVideo({
      id: "w",
      title: "w",
      scenes: [
        { id: "a", html: "title", sec: 2 },
        { id: "b", sec: 5, waiting: "branch x", board: "later" },
      ],
    });
    expect(planTimeline(script).total).toBe(2);
    expect(checkScript(script, [])).toEqual([]);
  });
});

describe("checkScript", () => {
  it("reports unknown recordings, templates and duplicate ids", () => {
    const broken = {
      id: "x",
      title: "x",
      scenes: [
        { id: "a", app: "nope", sec: 1 },
        { id: "a", html: "nope", sec: 1 },
      ],
    } as unknown as VideoScript;
    expect(checkScript(broken, ["wiki"])).toEqual([
      "a: unknown recording nope",
      "duplicate scene id a",
      "a: unknown html template nope",
    ]);
  });
});

describe("OpenRouter narration cache", () => {
  let dir = "";
  afterEach(() => {
    if (dir) rmSync(dir, { recursive: true, force: true });
  });

  it("asks the voice service once per line and serves re-renders from the cache", async () => {
    dir = mkdtempSync(join(tmpdir(), "zack-voice-"));
    const asked: string[] = [];
    const synthesize = async (text: string) => {
      asked.push(text);
      return new TextEncoder().encode(text);
    };
    const voice = voiceFor("en", "narrator");
    const lines = [
      { id: "a", text: "First line.", voice },
      { id: "b", text: "Second.", voice },
    ];
    const measure = (file: string) => readFileSync(file).length / 10;
    const first = await narrate({
      lines,
      voice,
      cacheDir: dir,
      synthesize,
      measure,
    });
    const second = await narrate({
      lines,
      voice,
      cacheDir: dir,
      measure, // cache-only render mode (no synthesizer)
    });
    expect(asked).toEqual(["First line.", "Second."]);
    expect(first.charsBilled).toBe(18);
    expect(second.charsBilled).toBe(0);
    expect(second.missing).toBe(0);
    expect(second.spoken.get("a")?.sec).toBeCloseTo(1.1);
  });

  it("treats a corrupt cache entry as a miss and publishes only measured audio", async () => {
    dir = mkdtempSync(join(tmpdir(), "zack-voice-"));
    const voice = voiceFor("de");
    const file = cacheFile(dir, "Test", voice);
    writeFileSync(file, "bad");
    const opts = {
      lines: [{ id: "sample", text: "Test" }],
      voice,
      cacheDir: dir,
      measure: (path: string) =>
        readFileSync(path, "utf8") === "good" ? 1 : 0,
      log: () => {},
    };
    expect((await narrate(opts)).missing).toBe(1);
    expect(
      (
        await narrate({
          ...opts,
          synthesize: async () => Buffer.from("broken"),
        })
      ).missing,
    ).toBe(1);
    expect(readFileSync(file, "utf8")).toBe("bad");
    expect(
      (await narrate({ ...opts, synthesize: async () => Buffer.from("good") }))
        .missing,
    ).toBe(0);
    expect(readFileSync(file, "utf8")).toBe("good");
  });
  it("uses the fixed speech endpoint and reports only the HTTP status", async () => {
    const original = globalThis.fetch;
    try {
      globalThis.fetch = Object.assign(
        async (url: Parameters<typeof fetch>[0], init?: RequestInit) => {
          expect(url).toBe("https://openrouter.ai/api/v1/audio/speech");
          expect(init?.verbose).toBe(false);
          expect(init?.redirect).toBe("error");
          expect(init?.referrerPolicy).toBe("no-referrer");
          expect([...new Headers(init?.headers).keys()].sort()).toEqual([
            "authorization",
            "content-type",
          ]);
          return new Response("private response detail", { status: 429 });
        },
        original,
      );
      await expect(
        openRouterTts("local-test")("Test", voiceFor("de")),
      ).rejects.toThrow(/^OpenRouter TTS answered 429$/);
    } finally {
      globalThis.fetch = original;
    }
  });
  it("redacts transport and body-read failures from errors and narration logs", async () => {
    dir = mkdtempSync(join(tmpdir(), "zack-voice-"));
    const original = globalThis.fetch;
    const dummy = "dummy-transport-secret";
    const voice = voiceFor("de");
    const fail = () => {
      throw new Error(`Authorization: Bearer ${dummy}`);
    };
    try {
      for (const mock of [
        async () => fail(),
        async () =>
          Object.assign(new Response(), { arrayBuffer: async () => fail() }),
      ]) {
        globalThis.fetch = Object.assign(mock, original);
        const synthesize = openRouterTts(dummy);
        const error = await synthesize("line", voice).catch((e) => e);
        expect(error).toBeInstanceOf(Error);
        expect(error.cause).toBeUndefined();
        expect(String(error)).not.toContain(dummy);
        const logs: string[] = [];
        const result = await narrate({
          cacheDir: dir,
          voice,
          lines: [{ id: "one", text: "line" }],
          measure: () => 1,
          synthesize,
          log: (msg) => logs.push(msg),
        });
        expect(result.missing).toBe(1);
        expect(logs.join(" ")).toContain("OpenRouter TTS");
        expect(logs.join(" ")).not.toContain(dummy);
      }
    } finally {
      globalThis.fetch = original;
    }
  });
  it("falls back cleanly to captions-only when uncached and no synthesizer is given", async () => {
    dir = mkdtempSync(join(tmpdir(), "zack-voice-"));
    const voice = voiceFor("de", "narrator");
    const result = await narrate({
      lines: [
        { id: "a", text: "Eins.", voice },
        { id: "b", text: "Zwei.", voice },
      ],
      voice,
      cacheDir: dir,
      measure: () => 1,
    });
    expect(result.spoken.size).toBe(0);
    expect(result.missing).toBe(2);
  });

  it("reads OPENROUTER_API_KEY only from the environment and hashes language/voice distinctly", () => {
    expect(openRouterKey({ OPENROUTER_API_KEY: " or-test " })).toBe("or-test");
    expect(openRouterKey({})).toBeUndefined();
    expect(cacheKey("Hello.", voiceFor("en", "narrator"))).not.toBe(
      cacheKey("Hello.", voiceFor("de", "narrator")),
    );
  });
});

describe("Earshot + product UI sound palette", () => {
  it("resolves every product UI role (with variant alternation) and film cue to an existing WAV file", () => {
    const palette = loadSoundPalette();
    const names = [
      "ui_press",
      "ui_press",
      "ui_toggle",
      "ui_complete",
      "ui_complete",
      "ui_clear",
      "ui_clear",
      "ui_drop",
      "ui_copy",
      "ui_success",
      "ui_error",
      "cut",
      "arrive",
      "wake",
      "brain_bed",
      "end_resolve",
    ] as const;
    const resolved = resolveCueEvents(
      names.map((cue, i) => ({ cue, at: i })),
      palette,
    );
    expect(resolved).toHaveLength(names.length);
    for (const item of resolved) expect(existsSync(item.file)).toBe(true);
    // Consecutive press/complete/clear cues alternate between _1 and _2 takes.
    expect(resolved[0].file).toMatch(/press_1\.wav$/);
    expect(resolved[1].file).toMatch(/press_2\.wav$/);
    expect(resolved[0].bus).toBe("ui");
    expect(resolved[0].lowpassHz).toBe(5500);
    expect(resolved[3].file).toMatch(/complete_1\.wav$/);
    expect(resolved[4].file).toMatch(/complete_2\.wav$/);
    expect(resolved[5].file).toMatch(/clear_1\.wav$/);
    expect(resolved[6].file).toMatch(/clear_2\.wav$/);
    expect(resolved[11].bus).toBe("film");
    palette.cues.cut.files = [];
    expect(() => resolveCueEvents([{ cue: "cut", at: 0 }], palette)).toThrow(
      "Missing sound cue cut",
    );
  });
});
