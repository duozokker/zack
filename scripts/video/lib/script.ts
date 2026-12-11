/**
 * The shape of one video script (`scripts/video/videos/<id>.ts`) and the pure
 * timing rules the renderer applies to it. No I/O here, so it is unit-tested.
 */

import type { SoundCueEvent } from "./sound.ts";

export type Aspect = "16x9" | "9x16";
export const ASPECTS: readonly Aspect[] = ["16x9", "9x16"];

export type Lang = "en" | "de";
/** One text for every language, or one per language. */
export type Text = string | Record<Lang, string>;

export const textIn = (value: Text | undefined, lang: Lang) =>
  value === undefined
    ? undefined
    : typeof value === "string"
      ? value
      : value[lang];

/** Replaces every `{ en, de }` object inside `value` with its `lang` text. */
export function localize<T>(value: T, lang: Lang): T {
  if (Array.isArray(value))
    return value.map((item) => localize(item, lang)) as T;
  if (value && typeof value === "object") {
    const keys = Object.keys(value);
    if (keys.length === 2 && keys.includes("en") && keys.includes("de"))
      return (value as Record<Lang, unknown>)[lang] as T;
    return Object.fromEntries(
      Object.entries(value).map(([k, v]) => [k, localize(v, lang)]),
    ) as T;
  }
  return value;
}

/** Narration voices; see `VOICES` in `lib/voice.ts`. */
export type VoiceRole = "narrator" | "agent";

/** HTML/CSS scenes in `scripts/video/scenes/`, recorded frame by frame. */
export const HTML_TEMPLATES = {
  /** Same context typed into a third fresh agent session. */
  "pain-repeat": { file: "pain-repeat.html", naturalSec: 8 },
  /** Four places with unanswered agent questions and a wall of text. */
  "pain-overload": { file: "pain-overload.html", naturalSec: 7 },
  /**
   * Generative 3D: people and their agents as one connected brain; a
   * handover travels along `data.route`. Optional `data.people`, `data.agents`.
   */
  brain: { file: "brain.html", naturalSec: 6 },
  /** One agent terminal window; `data.title`, `data.lines`. */
  terminal: { file: "terminal.html", naturalSec: 4 },
  /** Big centred line (`words`) with an optional `data.sub`. */
  title: { file: "turn-card.html", naturalSec: 3 },
  /** Logo, slogan, subline, URL from `brand.json`; `data` may override. */
  endcard: { file: "endcard.html", naturalSec: 4 },
} as const;
export type HtmlTemplate = keyof typeof HTML_TEMPLATES;

type SceneBase = {
  /** Unique within the script; used for file names and the README loop. */
  id: string;
  /** Planned length in seconds. Narration that runs longer stretches it. */
  sec: number;
  /** On-screen words. Short: one idea, at most about eight words. */
  words?: Text;
  /** Narration line, spoken from the start of the scene. */
  say?: Text;
  /** Who speaks `say`; default narrator. */
  voice?: VoiceRole;
  /**
   * Describe the missing feature for a storyboard-only scene. The renderer
   * skips any scene with this field set.
   */
  waiting?: string;
  /** What the shot shows, for storyboard-only scenes. */
  board?: string;
  /** Optional Earshot SFX cues (seconds from the start of this scene). */
  cues?: SoundCueEvent[];
};

export type HtmlScene = SceneBase & {
  html: HtmlTemplate;
  // biome-ignore lint/suspicious/noExplicitAny: free-form template payload
  data?: Record<string, any>;
};

export type AppScene = SceneBase & {
  /** Name of a screen recording in `lib/recordings.ts`. */
  app: string;
  // biome-ignore lint/suspicious/noExplicitAny: free-form recording options
  data?: Record<string, any>;
};

export type Scene = HtmlScene | AppScene;

export type VideoScript = {
  id: string;
  title: string;
  /** What the feature state is; shorts only show merged features. */
  feature?: string;
  /** Languages this script is written for; default English only. */
  langs?: Lang[];
  scenes: Scene[];
  /**
   * Optional README assets, made from the 16:9 render: an animated WebP
   * stitched from scene excerpts and a poster frame.
   */
  readme?: {
    dir: string;
    lang: Lang;
    loop: { scene: string; from: number; sec: number }[];
    poster: { scene: string; at: number };
  };
};

export function defineVideo(script: VideoScript): VideoScript {
  return script;
}

export const isAppScene = (scene: Scene): scene is AppScene => "app" in scene;

/** Pause before a narration line starts and after it ends, in seconds. */
export const VOICE_LEAD = 0.25;
export const VOICE_TAIL = 0.35;

export type PlannedScene = {
  scene: Scene;
  start: number;
  sec: number;
  /** Absolute start of the narration line, when there is audio for it. */
  voiceAt?: number;
};

/**
 * Lays the scenes end to end. A scene lasts its planned `sec`, or longer when
 * its narration needs the room, so a voice line is never cut off.
 */
export function planTimeline(
  script: VideoScript,
  voiceSec: ReadonlyMap<string, number> = new Map(),
): { scenes: PlannedScene[]; total: number } {
  let start = 0;
  const scenes = renderable(script).map((scene) => {
    const spoken = voiceSec.get(scene.id);
    const sec = round(
      spoken === undefined
        ? scene.sec
        : Math.max(
            scene.sec,
            Math.ceil((VOICE_LEAD + spoken + VOICE_TAIL) * 30) / 30,
          ),
    );
    const planned: PlannedScene = {
      scene,
      start: round(start),
      sec,
      voiceAt: spoken === undefined ? undefined : round(start + VOICE_LEAD),
    };
    start += sec;
    return planned;
  });
  return { scenes, total: round(start) };
}

const round = (n: number) => Math.round(n * 1000) / 1000;

export const renderable = (script: VideoScript) =>
  script.scenes.filter((scene) => !scene.waiting);

/** Problems a script has before anything is rendered. */
export function checkScript(
  script: VideoScript,
  knownRecordings: readonly string[],
): string[] {
  const problems: string[] = [];
  const ids = new Set<string>();
  for (const scene of script.scenes) {
    if (ids.has(scene.id)) problems.push(`duplicate scene id ${scene.id}`);
    ids.add(scene.id);
    if (!(scene.sec > 0)) problems.push(`${scene.id}: sec must be > 0`);
    if (scene.waiting) {
      if (!scene.board)
        problems.push(`${scene.id}: waiting scene needs a board`);
    } else if (isAppScene(scene)) {
      if (!knownRecordings.includes(scene.app))
        problems.push(`${scene.id}: unknown recording ${scene.app}`);
    } else if (!(scene.html in HTML_TEMPLATES)) {
      problems.push(`${scene.id}: unknown html template ${scene.html}`);
    }
    for (const lang of script.langs ?? ["en"]) {
      for (const field of ["words", "say"] as const) {
        const value = scene[field];
        if (value !== undefined && typeof value !== "string" && !value[lang])
          problems.push(`${scene.id}: ${field} has no ${lang} text`);
      }
      const words = textIn(scene.words, lang);
      if (words && words.split(/\s+/).length > 9)
        problems.push(`${scene.id}: words are longer than nine words`);
    }
  }
  const live = new Set(renderable(script).map((scene) => scene.id));
  for (const part of script.readme?.loop ?? [])
    if (!live.has(part.scene))
      problems.push(`readme loop: unknown scene ${part.scene}`);
  if (script.readme && !live.has(script.readme.poster.scene))
    problems.push(`readme poster: unknown scene ${script.readme.poster.scene}`);
  return problems;
}
