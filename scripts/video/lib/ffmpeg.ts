import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, statSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { interruptChild } from "./lifecycle.ts";

export function runFfmpeg(args: string[], label = "ffmpeg"): Promise<void> {
  return new Promise((resolve, reject) => {
    const proc = spawn(
      "ffmpeg",
      ["-hide_banner", "-loglevel", "error", ...args],
      {
        env: { PATH: process.env.PATH },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    interruptChild(proc);
    let stderr = "";
    proc.stderr.on("data", (chunk: Buffer) => {
      stderr += chunk.toString();
    });
    proc.on("error", (error) => reject(error));
    proc.on("close", (code) => {
      if (code === 0) resolve();
      else reject(new Error(`${label} failed (${code}): ${stderr.trim()}`));
    });
  });
}

export type StreamEncoder = {
  writeFrame: (jpeg: Buffer) => Promise<void>;
  finish: () => Promise<void>;
  frameCount: () => number;
};

/**
 * Opens an ffmpeg process receiving JPEG frames over stdin (`image2pipe`) and
 * writing a compact high-quality intermediate H.264 clip directly (zero loose
 * frame files on disk).
 */
export function openClipEncoder(opts: {
  outPath: string;
  fps: number;
  inputFps?: number;
  width: number;
  height: number;
  crf?: number;
}): StreamEncoder {
  mkdirSync(dirname(opts.outPath), { recursive: true });
  const inFps = opts.inputFps ?? opts.fps;
  const args = [
    "-hide_banner",
    "-loglevel",
    "error",
    "-y",
    "-f",
    "image2pipe",
    "-vcodec",
    "mjpeg",
    "-framerate",
    String(inFps),
    "-i",
    "pipe:0",
    "-vf",
    `scale=${opts.width}:${opts.height}:flags=lanczos,format=yuv420p`,
    "-c:v",
    "libx264",
    "-preset",
    "ultrafast",
    "-crf",
    String(opts.crf ?? 15),
    "-r",
    String(opts.fps),
    "-movflags",
    "+faststart",
    opts.outPath,
  ];
  const proc = spawn("ffmpeg", args, {
    env: { PATH: process.env.PATH },
    stdio: ["pipe", "ignore", "pipe"],
  });
  interruptChild(proc);
  let stderr = "";
  proc.stderr.on("data", (chunk: Buffer) => {
    stderr += chunk.toString();
  });
  let closed = false;
  let frames = 0;
  const done = new Promise<void>((resolve, reject) => {
    proc.on("error", reject);
    proc.on("close", (code) => {
      closed = true;
      if (code === 0) resolve();
      else
        reject(new Error(`ffmpeg encoder failed (${code}): ${stderr.trim()}`));
    });
  });

  void done.catch(() => {});
  proc.stdin.on("error", () => {});
  return {
    async writeFrame(jpeg: Buffer) {
      if (closed) throw new Error(`ffmpeg exited early: ${stderr.trim()}`);
      frames += 1;
      await new Promise<void>((res, rej) =>
        proc.stdin.write(jpeg, (err) => (err ? rej(err) : res())),
      );
    },
    async finish() {
      proc.stdin.end();
      await done;
    },
    frameCount: () => frames,
  };
}

/**
 * Overlays a transparent PNG caption layer onto a video clip with smooth
 * fade-in and fade-out while preserving CFR frame rate.
 */
export async function applyCaptionOverlay(opts: {
  inputClip: string;
  overlayPng: string;
  outputClip: string;
  durationSec: number;
  fps: number;
  overlayY?: number;
  fadeInDelay?: number;
  fadeDur?: number;
}) {
  mkdirSync(dirname(opts.outputClip), { recursive: true });
  const delay = opts.fadeInDelay ?? 0.25;
  const fade = opts.fadeDur ?? 0.25;
  const y = opts.overlayY ?? 860;
  const fadeOutStart = Math.max(
    delay + fade + 0.2,
    opts.durationSec - fade - 0.15,
  );
  const filter = [
    `[1:v]format=rgba,fade=t=in:st=${delay.toFixed(2)}:d=${fade.toFixed(2)}:alpha=1,fade=t=out:st=${fadeOutStart.toFixed(2)}:d=${fade.toFixed(2)}:alpha=1[cap]`,
    `[0:v][cap]overlay=0:${y}:shortest=1,format=yuv420p[out]`,
  ].join(";");
  await runFfmpeg(
    [
      "-y",
      "-i",
      opts.inputClip,
      "-loop",
      "1",
      "-framerate",
      String(opts.fps),
      "-t",
      opts.durationSec.toFixed(3),
      "-i",
      opts.overlayPng,
      "-filter_complex",
      filter,
      "-map",
      "[out]",
      "-c:v",
      "libx264",
      "-preset",
      "ultrafast",
      "-crf",
      "15",
      "-r",
      String(opts.fps),
      opts.outputClip,
    ],
    `caption-overlay(${opts.outputClip})`,
  );
}

/**
 * Concatenates encoded shot clips with clean hard cuts and encodes the final
 * web-ready MP4 under the size budget (target <= 6 MB for 16:9).
 */
export async function assembleMaster(opts: {
  clips: string[];
  outPath: string;
  listFile: string;
  fps: number;
  maxBytes?: number;
  initialCrf?: number;
}) {
  mkdirSync(dirname(opts.outPath), { recursive: true });
  const listContent = opts.clips
    .map((clip) => `file '${clip.replaceAll("'", "'\\''")}'`)
    .join("\n");
  writeFileSync(opts.listFile, `${listContent}\n`, "utf8");

  const maxBytes = opts.maxBytes ?? 5_800_000;
  let crf = opts.initialCrf ?? 24;
  for (let attempt = 0; attempt < 4; attempt++) {
    await runFfmpeg(
      [
        "-y",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
        opts.listFile,
        "-c:v",
        "libx264",
        "-preset",
        "fast",
        "-profile:v",
        "high",
        "-level",
        "4.2",
        "-crf",
        String(crf),
        "-pix_fmt",
        "yuv420p",
        "-r",
        String(opts.fps),
        "-movflags",
        "+faststart",
        "-an",
        opts.outPath,
      ],
      `assemble(${opts.outPath})`,
    );
    const size = statSync(opts.outPath).size;
    if (size <= maxBytes) return { size, crf };
    crf += 3;
  }
  return { size: statSync(opts.outPath).size, crf };
}

/**
 * Builds the looping README animated WebP from scene excerpts, in order,
 * with full 24-bit colour (no GIF banding).
 */
export async function buildReadmeLoop(opts: {
  parts: { clip: string; from: number; sec: number }[];
  outPath: string;
  width?: number;
  fps?: number;
  quality?: number;
}) {
  mkdirSync(dirname(opts.outPath), { recursive: true });
  const width = opts.width ?? 960;
  const fps = opts.fps ?? 18;
  const inputs = opts.parts.flatMap((part) => ["-i", part.clip]);
  const filter = [
    ...opts.parts.map(
      (part, i) =>
        `[${i}:v]trim=start=${part.from}:duration=${part.sec},setpts=PTS-STARTPTS,fps=${fps},scale=${width}:-2:flags=lanczos[p${i}]`,
    ),
    `${opts.parts.map((_, i) => `[p${i}]`).join("")}concat=n=${opts.parts.length}:v=1:a=0[v]`,
  ].join(";");
  await runFfmpeg(
    [
      "-y",
      ...inputs,
      "-filter_complex",
      filter,
      "-map",
      "[v]",
      "-vcodec",
      "libwebp_anim",
      "-lossless",
      "0",
      "-compression_level",
      "4",
      "-q:v",
      String(opts.quality ?? 75),
      "-loop",
      "0",
      "-an",
      opts.outPath,
    ],
    "readme-loop-webp",
  );
  return statSync(opts.outPath).size;
}

/**
 * Mixes narration lines and/or frame-synchronised product UI + Earshot film
 * SFX cues onto the silent video master.
 *
 * Acoustic hierarchy:
 * - With voice: narration at -16 LUFS (TP <= -1.5 dBTP); product UI clicks
 *   (`bus: "ui"`, "Glut im Glas" takes with 5.5 kHz 2nd-order low-pass)
 *   sit clearly below narration and above ambience (-2 dB trim, light ducking);
 *   Earshot film transitions & ambience (`bus: "film"`) sit further underneath
 *   (-8 dB trim, -8 dB sidechain duck during speech). Final -1.5 dBTP limiter.
 * - Without voice (captions-only fallback): UI interactions at 0 dB bus trim,
 *   film transitions/ambience at -4 dB bus trim, final -3.0 dBTP limiter.
 */
export async function muxAudio(opts: {
  video: string;
  lines: { file: string; at: number }[];
  sfx?: {
    file: string;
    at: number;
    gainDb?: number;
    bus?: "ui" | "film";
    lowpassHz?: number;
  }[];
  total: number;
  outPath: string;
}) {
  mkdirSync(dirname(opts.outPath), { recursive: true });
  const lines = opts.lines;
  const sfx = opts.sfx ?? [];
  if (!lines.length && !sfx.length) {
    await runFfmpeg(
      [
        "-y",
        "-i",
        opts.video,
        "-c",
        "copy",
        "-movflags",
        "+faststart",
        opts.outPath,
      ],
      "copy-master",
    );
    return statSync(opts.outPath).size;
  }

  const inputs: string[] = ["-i", opts.video];
  const filters: string[] = [];
  let idx = 1;

  // Build narration bus (if any lines exist).
  const lineLabels: string[] = [];
  for (const line of lines) {
    inputs.push("-i", line.file);
    const ms = Math.round(line.at * 1000);
    const label = `v${idx}`;
    filters.push(
      `[${idx}:a]aformat=sample_rates=48000:channel_layouts=stereo,adelay=${ms}|${ms}[${label}]`,
    );
    lineLabels.push(`[${label}]`);
    idx += 1;
  }

  // Split SFX cues into product UI interaction bus vs film transition/ambience bus.
  const uiLabels: string[] = [];
  const filmLabels: string[] = [];
  for (const cue of sfx) {
    inputs.push("-i", cue.file);
    const ms = Math.round(cue.at * 1000);
    const label = `s${idx}`;
    const lp =
      cue.lowpassHz && cue.lowpassHz > 0
        ? `,lowpass=f=${Math.round(cue.lowpassHz)}:poles=2`
        : "";
    const vol =
      cue.gainDb && cue.gainDb !== 0
        ? `,volume=${cue.gainDb.toFixed(1)}dB`
        : "";
    filters.push(
      `[${idx}:a]aformat=sample_rates=48000:channel_layouts=stereo${lp}${vol},adelay=${ms}|${ms}[${label}]`,
    );
    if (cue.bus === "ui") uiLabels.push(`[${label}]`);
    else filmLabels.push(`[${label}]`);
    idx += 1;
  }

  const dur = opts.total.toFixed(3);
  const sumBus = (labels: string[], out: string, trimDb: number) => {
    const trim = trimDb !== 0 ? `,volume=${trimDb}dB` : "";
    filters.push(
      labels.length === 1
        ? `${labels[0]}anull${trim},apad,atrim=0:${dur}[${out}]`
        : `${labels.join("")}amix=inputs=${labels.length}:normalize=0:dropout_transition=0${trim},apad,atrim=0:${dur}[${out}]`,
    );
  };

  if (lineLabels.length && (uiLabels.length || filmLabels.length)) {
    const keysNeeded =
      1 + (uiLabels.length ? 1 : 0) + (filmLabels.length ? 1 : 0);
    filters.push(
      lineLabels.length === 1
        ? `${lineLabels[0]}anull[vraw]`
        : `${lineLabels.join("")}amix=inputs=${lineLabels.length}:normalize=0:dropout_transition=0[vraw]`,
    );
    const splitOuts = [
      "[vout]",
      ...(uiLabels.length ? ["[vkey_ui]"] : []),
      ...(filmLabels.length ? ["[vkey_film]"] : []),
    ];
    filters.push(
      `[vraw]loudnorm=I=-16:TP=-1.5:LRA=11,apad,atrim=0:${dur},asplit=${keysNeeded}${splitOuts.join("")}`,
    );

    const mixInputs = ["[vout]"];
    if (uiLabels.length) {
      sumBus(uiLabels, "uiraw", -2);
      filters.push(
        `[uiraw][vkey_ui]sidechaincompress=threshold=0.02:ratio=2:attack=15:release=140:makeup=1[uiduck]`,
      );
      mixInputs.push("[uiduck]");
    }
    if (filmLabels.length) {
      sumBus(filmLabels, "filmraw", -8);
      filters.push(
        `[filmraw][vkey_film]sidechaincompress=threshold=0.015:ratio=6:attack=25:release=260:makeup=1[filmduck]`,
      );
      mixInputs.push("[filmduck]");
    }
    filters.push(
      `${mixInputs.join("")}amix=inputs=${mixInputs.length}:normalize=0:dropout_transition=0,alimiter=limit=0.78:attack=5:release=50:level=false:latency=true[a]`,
    );
  } else if (lineLabels.length) {
    filters.push(
      lineLabels.length === 1
        ? `${lineLabels[0]}anull[vraw]`
        : `${lineLabels.join("")}amix=inputs=${lineLabels.length}:normalize=0:dropout_transition=0[vraw]`,
    );
    filters.push(`[vraw]loudnorm=I=-16:TP=-1.5:LRA=11,apad,atrim=0:${dur}[a]`);
  } else {
    const mixInputs: string[] = [];
    if (uiLabels.length) {
      sumBus(uiLabels, "uibus", 0);
      mixInputs.push("[uibus]");
    }
    if (filmLabels.length) {
      sumBus(filmLabels, "filmbus", -4);
      mixInputs.push("[filmbus]");
    }
    filters.push(
      mixInputs.length === 1
        ? `${mixInputs[0]}alimiter=limit=0.70:attack=5:release=50[a]`
        : `${mixInputs.join("")}amix=inputs=${mixInputs.length}:normalize=0:dropout_transition=0,alimiter=limit=0.70:attack=5:release=50[a]`,
    );
  }

  // Measure the complete mix, including the ducked effects and pauses.
  // loudnorm's dynamic first pass on the speech bus can miss the program target.
  let output = "[a]";
  if (lines.length) {
    const meter = spawnSync(
      "ffmpeg",
      [
        "-hide_banner",
        "-nostats",
        ...inputs,
        "-filter_complex",
        `${filters.join(";")};[a]loudnorm=print_format=json[meter]`,
        "-map",
        "[meter]",
        "-f",
        "null",
        "-",
      ],
      { env: { PATH: process.env.PATH }, encoding: "utf8" },
    );
    const readout = /"input_i"\s*:\s*"([-\d.]+)"/.exec(meter.stderr ?? "");
    if (meter.status !== 0 || !readout)
      throw new Error("Could not measure the voiced program loudness");
    const pictureDuration = Number(
      execFileSync(
        "ffprobe",
        [
          "-v",
          "error",
          "-select_streams",
          "v:0",
          "-show_entries",
          "stream=duration",
          "-of",
          "csv=p=0",
          opts.video,
        ],
        { env: { PATH: process.env.PATH }, encoding: "utf8" },
      ).trim(),
    );
    const gain = -16 - Number(readout[1]);
    filters.push(
      `[a]volume=${gain.toFixed(2)}dB,alimiter=limit=0.78:level=false:latency=true,aresample=48000,apad,atrim=end_sample=${Math.round(pictureDuration * 48000)},asetpts=N/SR/TB[master]`,
    );
    output = "[master]";
  }

  await runFfmpeg(
    [
      "-y",
      ...inputs,
      "-filter_complex",
      filters.join(";"),
      "-map",
      "0:v",
      "-map",
      output,
      "-c:v",
      "copy",
      "-c:a",
      "aac",
      "-b:a",
      "128k",
      "-movie_timescale",
      "48000",
      "-movflags",
      "+faststart",
      opts.outPath,
    ],
    "mux-audio",
  );
  return statSync(opts.outPath).size;
}

/** Back-compat alias when only narration lines are passed. */
export const muxNarration = muxAudio;

/** Extracts a crisp poster JPEG frame from a clip at a given timestamp. */
export async function extractPosterFrame(opts: {
  clipPath: string;
  atSec: number;
  outPath: string;
}) {
  mkdirSync(dirname(opts.outPath), { recursive: true });
  await runFfmpeg(
    [
      "-y",
      "-ss",
      opts.atSec.toFixed(2),
      "-i",
      opts.clipPath,
      "-frames:v",
      "1",
      "-q:v",
      "2",
      opts.outPath,
    ],
    "extract-poster",
  );
  if (!existsSync(opts.outPath))
    throw new Error(`Poster frame was not created at ${opts.outPath}`);
  return statSync(opts.outPath).size;
}
