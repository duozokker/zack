/**
 * Narration via OpenRouter's Text-to-Speech endpoint (`POST /api/v1/audio/speech`).
 *
 * One audio file per script line, cached outside git in `~/.cache/zack-video/voice/`
 * (or `ZACK_VOICE_CACHE_DIR`) under a hash of model, voice, speed, format and
 * text. Filling the cache is a separate command (`bun run video:voice`) that
 * reads `OPENROUTER_API_KEY` from the environment. Video renders only read the
 * cache and fall back to captions + sound design when a line is not cached.
 */
import { spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { resolve, sep } from "node:path";
import type { Lang, VoiceRole } from "./script.ts";

export type Voice = {
  /** OpenRouter speech model id (from GET /api/v1/audio/speech/models). */
  model: string;
  /** Published voice id for that model. */
  voice: string;
  /** Playback speed when supported by the model (eleven-v3: 0.7..1.2). */
  speed?: number;
  /** Audio format requested from OpenRouter ("mp3" | "wav" | "pcm"). */
  responseFormat: "mp3" | "wav";
  /** Short rationale shown by --list and docs. */
  why: string;
};

/**
 * Per-language voice casting on OpenRouter `elevenlabs/eleven-v3`.
 *
 * Why `elevenlabs/eleven-v3`:
 * - Expressive, human phrasing without advert-announcer or robotic cadence.
 * - Native 70+ language pronunciation (including German compound nouns).
 * - Supports explicit `speed` (0.7..1.2) and direct MP3 output on OpenRouter
 *   (unlike `elevenlabs/eleven-v4`, which currently omits `speed`).
 */
export const VOICES: Record<Lang, Record<VoiceRole, Voice>> = {
  en: {
    narrator: {
      model: "elevenlabs/eleven-v3",
      voice: "chris",
      speed: 1.06,
      responseFormat: "mp3",
      why: "Warm, grounded, conversational American narrator; calm product-film pace.",
    },
    agent: {
      model: "elevenlabs/eleven-v3",
      voice: "daniel",
      speed: 1.08,
      responseFormat: "mp3",
      why: "Crisp, precise British voice; clearly distinct from the narrator without sounding robotic.",
    },
  },
  de: {
    narrator: {
      model: "elevenlabs/eleven-v3",
      voice: "roger",
      speed: 1.0,
      responseFormat: "mp3",
      why: "Says the product name the German way (george and brian say it the English way); calm and clear on German compound words at 1.0x.",
    },
    agent: {
      model: "elevenlabs/eleven-v3",
      voice: "sarah",
      speed: 1.04,
      responseFormat: "mp3",
      why: "Distinct voice for the agent’s replies alongside Roger’s narration.",
    },
  },
};

export const SAMPLE_LINES: Record<Lang, Record<VoiceRole, string>> = {
  de: {
    narrator:
      "Zack ist kein Gedächtnis für einen Agent. Es ist das gemeinsame Gehirn deiner Firma.",
    agent:
      "Toni, darf der Lichttest das Saalpult steuern? Ich empfehle unser Probepult.",
  },
  en: {
    narrator:
      "Zack is not memory for one agent. It is your company's shared brain.",
    agent:
      "Toni, may the lighting test send live cues? I recommend our rehearsal desk.",
  },
};

export function voiceFor(lang: Lang, role: VoiceRole = "narrator"): Voice {
  return VOICES[lang][role];
}

/** Turns one line of text into audio bytes. */
export type Synthesize = (text: string, voice: Voice) => Promise<Uint8Array>;
/** Length of an audio file in seconds. */
export type Measure = (file: string) => number;

export type Line = { id: string; text: string; voice?: Voice };
export type Spoken = { file: string; sec: number; cached: boolean };

export function cacheKey(text: string, voice: Voice) {
  return createHash("sha256")
    .update(
      JSON.stringify([
        voice.model,
        voice.voice,
        voice.speed ?? null,
        voice.responseFormat,
        text,
      ]),
    )
    .digest("hex")
    .slice(0, 24);
}

export function voiceCacheDir(input = process.env.ZACK_VOICE_CACHE_DIR) {
  const root = resolve(import.meta.dirname, "../../..");
  const dir = resolve(input ?? resolve(homedir(), ".cache/zack-video/voice"));
  function outside(path: string) {
    if (path === root || path.startsWith(root + sep))
      throw new Error("Voice cache must be outside the checkout.");
  }
  outside(dir);
  mkdirSync(dir, { recursive: true });
  outside(realpathSync(dir));
  return dir;
}

export function cachedDuration(file: string, measure: Measure) {
  if (existsSync(file)) {
    try {
      const sec = measure(file);
      if (Number.isFinite(sec) && sec > 0) return sec;
    } catch {}
  }
  return 0;
}

export function cacheFile(cacheDir: string, text: string, voice: Voice) {
  return resolve(cacheDir, `${cacheKey(text, voice)}.${voice.responseFormat}`);
}

/**
 * Resolves audio for lines from the cache, optionally calling `synthesize` for
 * cache misses. Without `synthesize` (normal render mode), only cached lines
 * are returned and uncached lines stay silent (captions + SFX fallback).
 */
export async function narrate(opts: {
  lines: Line[];
  voice: Voice;
  cacheDir: string;
  synthesize?: Synthesize;
  measure: Measure;
  log?: (message: string) => void;
}): Promise<{
  spoken: Map<string, Spoken>;
  charsBilled: number;
  missing: number;
}> {
  const log = opts.log ?? console.log;
  mkdirSync(opts.cacheDir, { recursive: true });
  const spoken = new Map<string, Spoken>();
  let charsBilled = 0;
  let missing = 0;
  let synthesize = opts.synthesize;
  for (const line of opts.lines) {
    const voice = line.voice ?? opts.voice;
    const file = cacheFile(opts.cacheDir, line.text, voice);
    let cached = true;
    let sec = cachedDuration(file, opts.measure);
    if (!sec) {
      if (!synthesize) {
        missing += 1;
        continue;
      }
      const tmp = `${file}.${randomUUID()}`;
      try {
        writeFileSync(tmp, await synthesize(line.text, voice), {
          flag: "wx",
          mode: 0o600,
        });
        sec = cachedDuration(tmp, opts.measure);
        if (!sec) throw new Error("Invalid synthesized audio");
        renameSync(tmp, file);
        charsBilled += line.text.length;
        cached = false;
      } catch (error) {
        log(
          `[voice] ${error instanceof Error ? error.message : String(error)} — stopping synthesis.`,
        );
        synthesize = undefined;
        missing += 1;
        continue;
      } finally {
        rmSync(tmp, { force: true });
      }
    }
    spoken.set(line.id, { file, sec, cached });
  }
  return { spoken, charsBilled, missing };
}

/**
 * Reads `OPENROUTER_API_KEY` from the environment only. Never reads `.env`
 * files or prints the value.
 */
export function openRouterKey(env = process.env): string | undefined {
  const value = env.OPENROUTER_API_KEY?.trim();
  return value || undefined;
}

const OPENROUTER_SPEECH_URL = "https://openrouter.ai/api/v1/audio/speech";

/** OpenRouter `/api/v1/audio/speech` synthesizer (OpenAI-compatible payload). */
export function openRouterTts(apiKey: string): Synthesize {
  return async (text, voice) => {
    const payload: Record<string, unknown> = {
      model: voice.model,
      input: text,
      voice: voice.voice,
      response_format: voice.responseFormat,
    };
    if (voice.speed !== undefined) payload.speed = voice.speed;
    let res: Response;
    try {
      res = await fetch(OPENROUTER_SPEECH_URL, {
        verbose: false,
        redirect: "error",
        referrerPolicy: "no-referrer",
        method: "POST",
        headers: {
          Authorization: `Bearer ${apiKey}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify(payload),
      });
    } catch {
      throw new Error("OpenRouter TTS request failed");
    }
    if (!res.ok) throw new Error(`OpenRouter TTS answered ${res.status}`);
    try {
      return new Uint8Array(await res.arrayBuffer());
    } catch {
      throw new Error("OpenRouter TTS audio read failed");
    }
  };
}

export const ffprobeSeconds: Measure = (file) => {
  const out = spawnSync(
    "ffprobe",
    [
      "-v",
      "error",
      "-show_entries",
      "format=duration",
      "-of",
      "default=nw=1:nk=1",
      file,
    ],
    { env: { PATH: process.env.PATH }, encoding: "utf8" },
  );
  const sec = Number.parseFloat(out.stdout);
  if (
    out.status !== 0 ||
    !Number.isFinite(sec) ||
    sec <= 0 ||
    spawnSync(
      "ffmpeg",
      [
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-i",
        file,
        "-map",
        "0:a:0",
        "-f",
        "null",
        "-",
      ],
      { env: { PATH: process.env.PATH }, stdio: "ignore" },
    ).status !== 0
  )
    throw new Error(`Cannot decode audio: ${file}`);
  return sec;
};
