/**
 * Loads the video sound palette from `scripts/video/sound/palette.json`.
 *
 * On-screen interaction cues (`ui_*`) use Zack's own "Glut im Glas" 48 kHz
 * takes in `scripts/video/sound/ui/` with round-robin
 * variant alternation (`press_1`/`press_2`, `complete_1`/`complete_2`,
 * `clear_1`/`clear_2`) and the smoked-glass 5.5 kHz 2nd-order low-pass.
 * Film cues (`cut`, `arrive`, `wake`, `brain_bed`, `end_resolve`) are built
 * around that palette with Earshot.
 */
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

export type UiCueName =
  | "ui_press"
  | "ui_toggle"
  | "ui_complete"
  | "ui_clear"
  | "ui_drop"
  | "ui_copy"
  | "ui_success"
  | "ui_error";

export type FilmCueName =
  | "cut"
  | "arrive"
  | "wake"
  | "brain_bed"
  | "end_resolve";

export type CueName = UiCueName | FilmCueName;

export type SoundBus = "ui" | "film";

export type SoundCueEvent = {
  cue: CueName;
  /** Offset in seconds from the start of the video (or scene). */
  at: number;
  /** Optional relative trim in dB on top of the palette cue gain. */
  gainDb?: number;
};

type PaletteEntry = {
  bus: SoundBus;
  files: string[];
  gainDb: number;
  lowpassHz?: number;
  durMs: number;
  role: string;
  says: string;
};

export type SoundPalette = {
  version: number;
  sampleRate: number;
  cues: Record<CueName, PaletteEntry>;
};

export type ResolvedSoundCue = {
  file: string;
  at: number;
  gainDb: number;
  bus: SoundBus;
  lowpassHz?: number;
};

const SOUND_DIR = resolve(import.meta.dirname, "../sound");

export function loadSoundPalette(
  palettePath = resolve(SOUND_DIR, "palette.json"),
): SoundPalette {
  return JSON.parse(readFileSync(palettePath, "utf8")) as SoundPalette;
}

export function resolveCueEvents(
  events: SoundCueEvent[],
  palette = loadSoundPalette(),
): ResolvedSoundCue[] {
  const out: ResolvedSoundCue[] = [];
  const variantCounters = new Map<CueName, number>();
  for (const ev of events) {
    const entry = palette.cues[ev.cue];
    if (!entry?.files?.length)
      throw new Error(`Missing sound cue ${ev.cue}: no WAV in palette`);
    const idx = variantCounters.get(ev.cue) ?? 0;
    variantCounters.set(ev.cue, idx + 1);
    const rel = entry.files[idx % entry.files.length];
    const file = resolve(SOUND_DIR, rel);
    if (!existsSync(file))
      throw new Error(`Missing sound cue ${ev.cue}: ${file}`);
    out.push({
      file,
      at: Math.max(0, ev.at),
      gainDb: (entry.gainDb ?? 0) + (ev.gainDb ?? 0),
      bus: entry.bus,
      lowpassHz: entry.lowpassHz,
    });
  }
  return out;
}
