/**
 * Fills the narration cache via OpenRouter (`/api/v1/audio/speech`).
 *
 * Reads `OPENROUTER_API_KEY` from the environment; never touches `.env` files.
 * Cached files live outside git in `~/.cache/zack-video/voice/` (override with
 * `ZACK_VOICE_CACHE_DIR`).
 *
 * Usage:
 *   OPENROUTER_API_KEY=... bun run video:voice --sample [--lang de|en|all]
 *   OPENROUTER_API_KEY=... bun run video:voice all --lang all
 *   OPENROUTER_API_KEY=... bun run video:voice company-brain --lang de
 *   bun run video:voice all --dry-run
 *
 * Optional audition overrides (great with --sample):
 *   --model elevenlabs/eleven-v4   override model id
 *   --voice chris                  override narrator voice id
 *   --speed 1.0                    override speed (omit for models without speed)
 */
import { resolve } from "node:path";
import { type Lang, renderable, textIn, type VoiceRole } from "./lib/script.ts";

import {
  cachedDuration,
  cacheFile,
  ffprobeSeconds,
  narrate,
  openRouterKey,
  openRouterTts,
  SAMPLE_LINES,
  type Voice,
  voiceCacheDir,
  voiceFor,
} from "./lib/voice.ts";
import { loadScript, scriptIds } from "./render.ts";

function parseArgs(argv: string[]) {
  const ids: string[] = [];
  let langs: Lang[] = ["de", "en"];
  let sample = false;
  let dryRun = false;
  let modelOverride: string | undefined;
  let voiceOverride: string | undefined;
  let speedOverride: number | undefined;
  let cacheDir = process.env.ZACK_VOICE_CACHE_DIR;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--sample") sample = true;
    else if (arg === "--dry-run") dryRun = true;
    else if (arg === "--lang") {
      const value = argv[++i];
      langs = value === "all" ? ["de", "en"] : [value as Lang];
    } else if (arg === "--cache-dir") cacheDir = resolve(argv[++i]);
    else if (arg === "--model") modelOverride = argv[++i];
    else if (arg === "--voice") voiceOverride = argv[++i];
    else if (arg === "--speed") speedOverride = Number(argv[++i]);
    else ids.push(arg);
  }
  return {
    ids,
    langs,
    sample,
    dryRun,
    cacheDir: voiceCacheDir(cacheDir),
    modelOverride,
    voiceOverride,
    speedOverride,
  };
}

function applyOverrides(
  base: Voice,
  role: VoiceRole,
  opts: { model?: string; voice?: string; speed?: number },
): Voice {
  const next: Voice = { ...base };
  if (opts.model) {
    next.model = opts.model;
    // Models like elevenlabs/eleven-v4 or gemini-* do not accept speed.
    if (/eleven-v4|gemini/i.test(opts.model)) next.speed = undefined;
    if (/gemini/i.test(opts.model)) next.responseFormat = "wav";
  }
  if (opts.voice && role === "narrator") next.voice = opts.voice;
  if (opts.speed !== undefined && Number.isFinite(opts.speed))
    next.speed = opts.speed;
  return next;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  delete process.env.BUN_CONFIG_VERBOSE_FETCH;
  const key = openRouterKey();
  let synth = key ? openRouterTts(key) : undefined;
  const keyHint = key
    ? ""
    : " Set OPENROUTER_API_KEY to synthesize missing audio.";

  if (args.sample) {
    const sampleDir = voiceCacheDir(resolve(args.cacheDir, "samples"));
    let totalChars = 0;
    const plan: { lang: Lang; role: VoiceRole; text: string; voice: Voice }[] =
      [];
    for (const lang of args.langs) {
      for (const role of ["narrator", "agent"] as const) {
        const text = SAMPLE_LINES[lang][role];
        const voice = applyOverrides(voiceFor(lang, role), role, {
          model: args.modelOverride,
          voice: args.voiceOverride,
          speed: args.speedOverride,
        });
        totalChars += text.length;
        plan.push({ lang, role, text, voice });
      }
    }
    if (args.dryRun) {
      console.log(`[voice] Sample dry-run (${totalChars} chars total):`);
      for (const item of plan) {
        console.log(
          `  ${item.lang}/${item.role} -> ${item.voice.model} (${item.voice.voice}${item.voice.speed ? ` @ ${item.voice.speed}x` : ""}): "${item.text}"`,
        );
      }
      return;
    }
    console.log(
      `[voice] Generating ${plan.length} sample clip(s) (${totalChars} chars) into ${sampleDir} …`,
    );
    const missing: string[] = [];
    for (const item of plan) {
      const { spoken } = await narrate({
        cacheDir: sampleDir,
        voice: item.voice,
        lines: [{ id: "sample", text: item.text }],
        measure: ffprobeSeconds,
        synthesize: synth,
      });
      const clip = spoken.get("sample");
      if (!clip) {
        synth = undefined;
        missing.push(`${item.lang}/${item.role}`);
        continue;
      }
      const { file: out, sec } = clip;
      console.log(
        `  - ${out} (${sec.toFixed(2)} s, ${item.voice.model}, voice=${item.voice.voice})`,
      );
    }
    if (missing.length)
      throw new Error(
        `Missing voice samples: ${missing.join(", ")}.${keyHint}`,
      );
    return;
  }

  const all = scriptIds();
  const ids = !args.ids.length || args.ids.includes("all") ? all : args.ids;
  const scripts = await Promise.all(ids.map(loadScript));

  let totalLines = 0;
  let cachedCount = 0;
  let toBillChars = 0;
  const jobs: {
    id: string;
    lang: Lang;
    lines: { id: string; text: string; voice: Voice }[];
  }[] = [];

  for (const script of scripts) {
    const available = script.langs ?? ["en"];
    for (const lang of args.langs.filter((l) => available.includes(l))) {
      const lines = renderable(script).flatMap((scene) => {
        const text = textIn(scene.say, lang);
        if (!text) return [];
        const role = scene.voice ?? "narrator";
        const voice = applyOverrides(voiceFor(lang, role), role, {
          model: args.modelOverride,
          voice: args.voiceOverride,
          speed: args.speedOverride,
        });
        return [{ id: scene.id, text, voice }];
      });
      for (const line of lines) {
        totalLines += 1;
        if (
          cachedDuration(
            cacheFile(args.cacheDir, line.text, line.voice),
            ffprobeSeconds,
          )
        )
          cachedCount += 1;
        else toBillChars += line.text.length;
      }
      jobs.push({ id: script.id, lang, lines });
    }
  }

  console.log(
    `[voice] Cache dir: ${args.cacheDir}\n[voice] Lines: ${totalLines} total, ${cachedCount} already cached, ${totalLines - cachedCount} uncached (${toBillChars} chars).`,
  );
  if (args.dryRun) {
    for (const job of jobs) {
      console.log(`  ${job.id} [${job.lang}]: ${job.lines.length} lines`);
    }
    return;
  }
  if (totalLines - cachedCount === 0) {
    console.log("[voice] Cache is already complete; nothing to synthesize.");
    return;
  }
  const missing: string[] = [];
  let billed = 0;
  for (const job of jobs) {
    const res = await narrate({
      lines: job.lines,
      voice: voiceFor(job.lang, "narrator"),
      cacheDir: args.cacheDir,
      synthesize: synth,
      measure: ffprobeSeconds,
    });
    if (res.missing) synth = undefined;
    for (const line of job.lines)
      if (!res.spoken.has(line.id))
        missing.push(`${job.id}/${job.lang}/${line.id}`);
    billed += res.charsBilled;
    console.log(
      `  ${job.id} [${job.lang}]: ${res.spoken.size}/${job.lines.length} ready (${res.charsBilled} chars sent)`,
    );
  }
  if (missing.length)
    throw new Error(`Missing voice lines: ${missing.join(", ")}.${keyHint}`);
  console.log(`[voice] Done. Total characters sent to OpenRouter: ${billed}`);
}

if (import.meta.main)
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  });
