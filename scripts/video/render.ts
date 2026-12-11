/**
 * Renders Zack videos from script files in `scripts/video/videos/`.
 *
 *   bun run video company-brain --lang de           # one video, 16:9 and 9:16
 *   bun run video handoff --lang de --format 16x9
 *   bun run video all --lang de                     # every German video
 *   bun run video all --lang en --readme            # every English video + README assets
 *   bun run video all --lang all                    # both languages in one command
 *   bun run video --list                            # scripts, voices and recordings
 *
 * Options:
 *   --format 16x9|9x16|all   aspect ratios (default all)
 *   --lang de|en|all         languages (default all languages defined on the script)
 *   --no-voice               ignore cached narration (captions + SFX only)
 *   --no-sound               disable Earshot sound design layer
 *   --readme                 also write compact README WebP/poster into docs/video/
 *   --out-dir <dir>          directory for final MP4 renders (default out/video/<id>)
 *
 * Voice cache: filled separately via `OPENROUTER_API_KEY=... bun run video:voice`.
 * Renders read the cache when present and fall back to captions + Earshot SFX.
 * Intermediates live in a disposable subdirectory of the output folder and are deleted immediately after each video.
 */
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
} from "node:fs";
import { basename, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import {
  applyCaptionOverlay,
  assembleMaster,
  buildReadmeLoop,
  extractPosterFrame,
  muxAudio,
  runFfmpeg,
} from "./lib/ffmpeg.ts";
import { withCaptureSignals } from "./lib/lifecycle.ts";
import { launchDemoBrowser } from "./lib/playwright.ts";
import { recordHtmlScene, recordLiveShot } from "./lib/recorder.ts";
import {
  DESKTOP_ZOOM,
  RECORDINGS,
  type RecordingEnv,
  withTakeIds,
} from "./lib/recordings.ts";
import {
  ASPECTS,
  type Aspect,
  checkScript,
  HTML_TEMPLATES,
  isAppScene,
  type Lang,
  localize,
  type PlannedScene,
  planTimeline,
  renderable,
  textIn,
  type VideoScript,
} from "./lib/script.ts";
import { ensureDevServer, REPO_ROOT, signInContext } from "./lib/server.ts";
import {
  loadSoundPalette,
  resolveCueEvents,
  type SoundCueEvent,
} from "./lib/sound.ts";
import {
  ffprobeSeconds,
  narrate,
  VOICES,
  voiceCacheDir,
  voiceFor,
} from "./lib/voice.ts";

const VIDEO_DIR = resolve(REPO_ROOT, "scripts/video");
const SCRIPTS_DIR = resolve(VIDEO_DIR, "videos");
const SCENES_DIR = resolve(VIDEO_DIR, "scenes");
const OUT_ROOT = resolve(REPO_ROOT, "out/video");
const FPS = 60;

type Brand = {
  productName: string;
  wordmarkRaster: string;
  demoOrigin: string;
  urlLabel: string;
  slogan: Record<Lang, string>;
  subline: Record<Lang, string>;
};

const brand = JSON.parse(
  readFileSync(resolve(VIDEO_DIR, "brand.json"), "utf8"),
) as Brand;

export function scriptIds() {
  return readdirSync(SCRIPTS_DIR)
    .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts"))
    .map((name) => basename(name, ".ts"))
    .sort();
}

export async function loadScript(id: string): Promise<VideoScript> {
  const mod = await import(resolve(SCRIPTS_DIR, `${id}.ts`));
  return mod.default as VideoScript;
}

function parseArgs(argv: string[]) {
  const ids: string[] = [];
  let formats: Aspect[] = [...ASPECTS];
  let langs: Lang[] | undefined;

  let outDir: string | undefined;

  let voice = true;
  let sound = true;
  let readme = false;
  let list = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--format") {
      const value = argv[++i];
      formats = value === "all" ? [...ASPECTS] : [value as Aspect];
    } else if (arg === "--lang") {
      const value = argv[++i];
      langs = value === "all" ? ["de", "en"] : [value as Lang];
    } else if (arg === "--out-dir") outDir = resolve(argv[++i]);
    else if (arg === "--no-voice") voice = false;
    else if (arg === "--no-sound") sound = false;
    else if (arg === "--readme") readme = true;
    else if (arg === "--list") list = true;
    else if (arg.startsWith("-")) throw new Error(`Unknown option: ${arg}`);
    else ids.push(arg);
  }
  return {
    ids,
    formats,
    langs,
    outDir,
    voice,
    sound,
    readme,
    list,
  };
}

const size = (bytes: number) =>
  bytes >= 1_048_576
    ? `${(bytes / 1_048_576).toFixed(2)} MB`
    : `${Math.round(bytes / 1024)} KB`;

type Job = {
  script: VideoScript;
  lang: Lang;
  scenes: PlannedScene[];
  total: number;
  audio: Map<string, string>;
  missingLines: number;
};

async function main() {
  const started = performance.now();
  const args = parseArgs(process.argv.slice(2));
  const all = scriptIds();
  if (args.list || !args.ids.length) {
    console.log("Scripts:");
    for (const id of all) {
      const script = await loadScript(id);
      const waiting = script.scenes.filter((scene) => scene.waiting);
      console.log(
        `  ${id} [${(script.langs ?? ["en"]).join(", ")}] ${planTimeline(script).total.toFixed(1)} s${waiting.length ? `, ${waiting.length} shot(s) waiting` : ""}`,
      );
    }
    console.log("\nVoices (OpenRouter /api/v1/audio/speech):");
    for (const [lang, roles] of Object.entries(VOICES)) {
      for (const [role, v] of Object.entries(roles)) {
        console.log(
          `  ${lang}/${role}: ${v.model} · voice=${v.voice}${v.speed ? ` @ ${v.speed}x` : ""} — ${v.why}`,
        );
      }
    }
    console.log("\nRecordings:");
    for (const [name, rec] of Object.entries(RECORDINGS))
      console.log(`  ${name} — ${rec.shows}`);
    if (!args.ids.length && !args.list)
      console.log(
        "\nUsage: bun run video <id|all> [--lang de|en|all] [--format 16x9|9x16|all] [--readme] [--out-dir <dir>]",
      );
    return;
  }

  const ids = args.ids.includes("all") ? all : args.ids;
  const scripts = await Promise.all(ids.map(loadScript));
  for (const script of scripts) {
    const problems = checkScript(script, Object.keys(RECORDINGS));
    if (problems.length)
      throw new Error(`${script.id}: ${problems.join("; ")}`);
  }

  const palette = args.sound ? loadSoundPalette() : undefined;

  // Read narration strictly from cache (never bill OpenRouter during render).
  const jobs: Job[] = [];
  let totalMissing = 0;
  for (const script of scripts) {
    const available = script.langs ?? ["en"];
    const langs = (args.langs ?? available).filter((lang) =>
      available.includes(lang),
    );
    if (!renderable(script).length) {
      console.log(`[video] ${script.id}: storyboard only (no live scenes).`);
      continue;
    }
    for (const lang of langs) {
      const lines = renderable(script).flatMap((scene) => {
        const text = textIn(scene.say, lang);
        return text
          ? [
              {
                id: scene.id,
                text,
                voice: voiceFor(lang, scene.voice ?? "narrator"),
              },
            ]
          : [];
      });
      const voiced = args.voice
        ? await narrate({
            lines,
            voice: voiceFor(lang, "narrator"),
            cacheDir: voiceCacheDir(),
            measure: ffprobeSeconds,
          })
        : { spoken: new Map(), charsBilled: 0, missing: lines.length };
      totalMissing += voiced.missing;
      const plan = planTimeline(
        script,
        new Map([...voiced.spoken].map(([id, spoken]) => [id, spoken.sec])),
      );
      jobs.push({
        script,
        lang,
        ...plan,
        audio: new Map([...voiced.spoken].map(([id, s]) => [id, s.file])),
        missingLines: voiced.missing,
      });
      console.log(
        `[video] ${script.id} ${lang}: ${plan.total.toFixed(1)} s, ${voiced.spoken.size}/${lines.length} cached voice lines${args.sound ? ", Earshot SFX on" : ", SFX off"}`,
      );
    }
  }
  if (args.voice && totalMissing > 0) {
    console.log(
      `[voice] ${totalMissing} line(s) not in cache (${voiceCacheDir()}); rendering captions + SFX fallback.\n` +
        `        To fill cache: OPENROUTER_API_KEY=... bun run video:voice all --lang all`,
    );
  }
  if (!jobs.length) return;

  // Group jobs by language so each language renders against its own clean workspace.
  const byLang = new Map<Lang, Job[]>();
  for (const job of jobs) {
    const list = byLang.get(job.lang) ?? [];
    list.push(job);
    byLang.set(job.lang, list);
  }

  const browser = await launchDemoBrowser();
  const outputs: string[] = [];

  try {
    for (const [lang, langJobs] of byLang.entries()) {
      const server = await ensureDevServer({
        lang,
      });
      try {
        for (const job of langJobs) {
          const { script } = job;
          const targetDir = args.outDir ?? resolve(OUT_ROOT, script.id);
          mkdirSync(targetDir, { recursive: true });
          const tmp = mkdtempSync(
            join(targetDir, `.zack-video-${script.id}-${lang}-`),
          );
          try {
            for (const aspect of args.formats) {
              console.log(`\n[video] === ${script.id} ${lang} ${aspect} ===`);
              const { clips, cues } = await renderScenes({
                browser,
                server,
                aspect,
                lang,
                scenes: job.scenes,
                tmp,
              });
              const silent = resolve(tmp, `${aspect}-silent.mp4`);
              await assembleMaster({
                clips: clips.map((clip) => clip.path),
                outPath: silent,
                listFile: resolve(tmp, `${aspect}-concat.txt`),
                fps: FPS,
                maxBytes: aspect === "16x9" ? 7_500_000 : 8_500_000,
                initialCrf: 25,
              });
              const outPath = resolve(
                targetDir,
                `${script.id}-${lang}-${aspect}.mp4`,
              );
              const voiceTrack = job.scenes
                .filter(
                  (p) => p.voiceAt !== undefined && job.audio.has(p.scene.id),
                )
                .map((p) => ({
                  file: job.audio.get(p.scene.id) as string,
                  at: p.voiceAt as number,
                }));
              const sfxTrack = palette ? resolveCueEvents(cues, palette) : [];
              const uiSummary = cues
                .filter((c) => c.cue.startsWith("ui_"))
                .map((c) => `${c.cue}@${c.at.toFixed(2)}s`)
                .join(", ");
              if (uiSummary) console.log(`  [sfx] UI cues: ${uiSummary}`);
              const bytes = await muxAudio({
                video: silent,
                lines: voiceTrack,
                sfx: sfxTrack,
                total: job.total,
                outPath: resolve(tmp, "master.mp4"),
              });
              renameSync(resolve(tmp, "master.mp4"), outPath);
              outputs.push(
                `${outPath} (${size(bytes)}, ${job.total.toFixed(1)} s, ${sfxTrack.length} SFX cues)`,
              );

              // Generate README assets (animated WebP preview + poster).
              if (
                aspect === "16x9" &&
                script.readme &&
                args.readme &&
                script.readme.lang === lang
              ) {
                const byId = new Map(clips.map((clip) => [clip.id, clip.path]));
                const dir = resolve(REPO_ROOT, script.readme.dir);
                const webpName =
                  script.id === "company-brain"
                    ? "preview.webp"
                    : `${script.id}-preview.webp`;
                const posterName =
                  script.id === "company-brain"
                    ? "poster.jpg"
                    : `${script.id}-poster.jpg`;
                const loop = resolve(dir, webpName);
                const loopBytes = await buildReadmeLoop({
                  parts: script.readme.loop.map((part) => ({
                    clip: byId.get(part.scene) as string,
                    from: part.from,
                    sec: part.sec,
                  })),
                  outPath: loop,
                  width: script.id === "company-brain" ? 960 : 720,
                  fps: 16,
                  quality: 74,
                });
                outputs.push(`${loop} (${size(loopBytes)})`);
                const poster = resolve(dir, posterName);
                const posterBytes = await extractPosterFrame({
                  clipPath: byId.get(script.readme.poster.scene) as string,
                  atSec: script.readme.poster.at,
                  outPath: poster,
                });
                outputs.push(`${poster} (${size(posterBytes)})`);
              }
            }
          } finally {
            rmSync(tmp, { recursive: true, force: true });
          }
        }
      } finally {
        await server.stop();
      }
    }
  } finally {
    await browser.close();
  }
  console.log(
    `\n[video] Done in ${((performance.now() - started) / 1000).toFixed(0)} s.`,
  );
  for (const line of outputs) console.log(`  - ${line}`);
}

async function renderScenes(opts: {
  // biome-ignore lint/suspicious/noExplicitAny: playwright Browser
  browser: any;
  server: {
    baseUrl: string;
    databaseUrl: string;
    otp: string;
    ownerEmail: string;
  };
  aspect: Aspect;
  lang: Lang;
  scenes: PlannedScene[];
  tmp: string;
}) {
  const { browser, server, aspect, lang, tmp } = opts;
  const isMobile = aspect === "9x16";
  const [width, height] = isMobile ? [1080, 1920] : [1920, 1080];
  const [appWidth, appHeight] = isMobile ? [780, 1688] : [1920, 1080];

  // biome-ignore lint/suspicious/noExplicitAny: playwright BrowserContext
  const appContexts = new Map<string, any>();
  const sessions: RecordingEnv["sessions"] = new Map();
  const take: RecordingEnv["take"] = {};
  // Terminal beats have no page of their own; they only name the take's fixtures.
  const takeEnv = {
    baseUrl: server.baseUrl,
    databaseUrl: server.databaseUrl,
    otp: server.otp,
    lang,
    sessions,
    take,
  } as RecordingEnv;
  const appPage = async (email: string) => {
    const existing = appContexts.get(email);
    if (existing) return existing.pages()[0];
    const ctx = await browser.newContext({
      viewport: isMobile
        ? { width: 390, height: 844 }
        : { width: 1920 / DESKTOP_ZOOM, height: 1080 / DESKTOP_ZOOM },
      deviceScaleFactor: isMobile ? 2 : DESKTOP_ZOOM,
      locale: lang === "de" ? "de-DE" : "en-US",
      colorScheme: "dark",
      hasTouch: isMobile,
      isMobile,
      permissions: ["clipboard-read", "clipboard-write"],
    });
    await signInContext(ctx, server.baseUrl, email, server.otp);
    const originUrl = new URL(server.baseUrl);
    await ctx.addCookies([
      {
        name: "zack_lang_force",
        value: lang,
        domain: originUrl.hostname,
        path: "/",
      },
    ]);
    const page = await ctx.newPage();
    // Show the fictional demo origin instead of localhost in prompts.
    // biome-ignore lint/suspicious/noExplicitAny: playwright Route
    const rewrite = async (route: any) => {
      try {
        const response = await route.fetch({ maxRedirects: 0 });
        if (
          response.status() >= 300 &&
          response.status() < 400 &&
          response.headers().location
        ) {
          await route.abort();
          return;
        }
        const body = (await response.text())
          .replaceAll(server.baseUrl, brand.demoOrigin)
          .replace(/http:\/\/localhost:\d+/g, brand.demoOrigin);
        await route.fulfill({ response, body });
      } catch {
        await route.abort().catch(() => undefined);
      }
    };
    await page.route("**/api/v1/onboarding.prompt", rewrite);
    await page.route((url: URL) => url.pathname === "/agents", rewrite);
    appContexts.set(email, ctx);
    return page;
  };

  const htmlCtx = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor: 1,
  });
  const htmlPage = await htmlCtx.newPage();
  const captionCtx = await browser.newContext({
    viewport: { width, height: isMobile ? 260 : 220 },
    deviceScaleFactor: 1,
  });
  const captionPage = await captionCtx.newPage();
  await captionPage.goto(
    pathToFileURL(resolve(SCENES_DIR, "caption-overlay.html")).href,
  );
  await captionPage.evaluate(() => document.fonts.ready);

  let bezel: string | undefined;
  if (isMobile) {
    bezel = resolve(tmp, "phone-backdrop.png");
    await htmlPage.goto(
      pathToFileURL(resolve(SCENES_DIR, "phone-backdrop.html")).href,
    );
    await htmlPage.screenshot({ path: bezel, omitBackground: true });
  }

  const clips: { id: string; path: string }[] = [];
  const cues: SoundCueEvent[] = [];

  try {
    for (const [index, planned] of opts.scenes.entries()) {
      const { scene, start, sec } = planned;
      const name = `${aspect}-${String(index + 1).padStart(2, "0")}-${scene.id}`;
      const out = resolve(tmp, `${name}.mp4`);

      // Add any script-declared scene cues anchored to scene start.
      for (const ev of scene.cues ?? []) {
        cues.push({
          cue: ev.cue,
          at: Math.max(0, start + ev.at),
          gainDb: ev.gainDb,
        });
      }

      if (!isAppScene(scene)) {
        const template = HTML_TEMPLATES[scene.html];
        await recordHtmlScene({
          page: htmlPage,
          url: pathToFileURL(resolve(SCENES_DIR, template.file)).href,
          outPath: out,
          durationSec: sec,
          width,
          height,
          fps: FPS,
          timeScale: template.naturalSec / sec,
          payload: {
            aspect,
            lang,
            caption: textIn(scene.words, lang),
            headline: textIn(scene.words, lang),
            logoUrl: pathToFileURL(resolve(REPO_ROOT, brand.wordmarkRaster))
              .href,
            productName: brand.productName,
            slogan: brand.slogan[lang],
            subline: brand.subline[lang],
            urlLabel: brand.urlLabel,
            ...(await withTakeIds(localize(scene.data, lang), takeEnv)),
          },
        });
        clips.push({ id: scene.id, path: out });
        continue;
      }

      const recording = RECORDINGS[scene.app];
      const page = await appPage(recording.as ?? server.ownerEmail);
      const env: RecordingEnv = {
        page,
        baseUrl: server.baseUrl,
        databaseUrl: server.databaseUrl,
        otp: server.otp,
        isMobile,
        demoOrigin: brand.demoOrigin,
        lang,
        sec,
        data: localize(scene.data ?? {}, lang),
        state: {},
        take,
        sessions,
        cue: async () => {},
        cutTo: (prepare) => prepare(),
      };
      await recording.open(env);
      const raw = resolve(tmp, `${name}-raw.mp4`);
      const localCues: SoundCueEvent[] = [];
      const frameAt = await recordLiveShot({
        paceToFit: sec > scene.sec,
        page,
        outPath: raw,
        durationSec: sec,
        width: appWidth,
        height: appHeight,
        fps: FPS,
        action: async (captureCueFrame, cutTo) => {
          env.cutTo = cutTo;
          env.cue = async (cueName, gainDb) => {
            localCues.push({
              cue: cueName,
              at: await captureCueFrame(),
              gainDb,
            });
          };
          await recording.act(env);
        },
      });
      for (const ev of localCues) {
        cues.push({ ...ev, at: start + frameAt(ev.at) });
      }
      let framed = raw;
      if (bezel) {
        framed = resolve(tmp, `${name}-phone.mp4`);
        await frameInPhone(raw, bezel, framed);
      }
      const words = textIn(scene.words, lang);
      if (words) {
        const png = resolve(tmp, `${name}-caption.png`);
        await captionPage.evaluate(
          (payload: { text: string; aspect: Aspect }) =>
            (
              window as unknown as { __setCaption: (p: unknown) => void }
            ).__setCaption(payload),
          { text: words, aspect },
        );
        await captionPage.waitForTimeout(40);
        await captionPage.screenshot({ path: png, omitBackground: true });
        await applyCaptionOverlay({
          inputClip: framed,
          overlayPng: png,
          outputClip: out,
          durationSec: sec,
          fps: FPS,
          overlayY: isMobile ? 0 : height - 220,
        });
      } else {
        await runFfmpeg(["-y", "-i", framed, "-c", "copy", out], "copy");
      }
      clips.push({ id: scene.id, path: out });
    }
  } finally {
    for (const ctx of appContexts.values()) await ctx.close();
    await htmlCtx.close();
    await captionCtx.close();
  }
  return { clips, cues };
}

/** Places a 780×1688 phone recording inside the 1080×1920 bezel artwork. */
async function frameInPhone(raw: string, bezel: string, out: string) {
  await runFfmpeg(
    [
      "-y",
      "-f",
      "lavfi",
      "-i",
      `color=c=0x04050b:s=1080x1920:r=${FPS}`,
      "-i",
      raw,
      "-loop",
      "1",
      "-framerate",
      String(FPS),
      "-i",
      bezel,
      "-filter_complex",
      [
        "[1:v]scale=720:1540:flags=lanczos[phone]",
        "[0:v][phone]overlay=180:308:shortest=1[mid]",
        "[mid][2:v]overlay=0:0:shortest=1,format=yuv420p[out]",
      ].join(";"),
      "-map",
      "[out]",
      "-c:v",
      "libx264",
      "-preset",
      "ultrafast",
      "-crf",
      "15",
      "-r",
      String(FPS),
      out,
    ],
    "phone-frame",
  );
}

if (import.meta.main)
  withCaptureSignals(main).catch((error) => {
    console.error(error);
    process.exit(1);
  });
