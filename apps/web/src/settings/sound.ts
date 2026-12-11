import { getPrefs, subscribePrefs } from "./prefs";
import palette from "./sound-palette.json";

/**
 * Zack's restrained UI sound engine ("Glut im Glas").
 *
 * One AudioContext (created on the first trusted user gesture), one 24 kHz mono
 * PCM WAV sprite (fetched and decoded once after that gesture), one gain bus,
 * and two voices. Nothing plays before a trusted interaction, when sound is off
 * on this device, while the tab is hidden or unfocused, or under
 * `prefers-reduced-motion`.
 *
 * Declarative wiring via `bindUiSound(document)`:
 *   - `data-sound="press"` on opted-in primary action buttons (plays on trusted click)
 *   - `data-sound="toggle"` on switches (plays on trusted change; skipped on
 *     `data-sound-master` which plays `toggle` only when switched on)
 */

export type SoundRole =
  | "press"
  | "toggle"
  | "complete"
  | "clear"
  | "drop"
  | "copy"
  | "success"
  | "error";

export type Slice = readonly [number, number]; // [offset_ms, duration_ms]
export type SpriteMap = Readonly<Record<string, readonly number[]>>;

export interface UiSoundOptions {
  loadBuffer?: () => Promise<ArrayBuffer>;
  map: SpriteMap;
  gains: Readonly<Record<SoundRole, number>>;
  detuneCents?: Partial<Readonly<Record<SoundRole, number>>>;
  isEnabled?: () => boolean;
}

export interface UiSoundEngine {
  bind(root?: Document | Element): () => void;
  play(role: SoundRole): boolean;
  unlockFromGesture(event: Event): void;
  sync(): void;
  dispose(): void;
}

export const ROLE_COOLDOWN_MS = 150;
export const TACTILE_COOLDOWN_MS = 80;

const ROLES: readonly SoundRole[] = [
  "press",
  "toggle",
  "complete",
  "clear",
  "drop",
  "copy",
  "success",
  "error",
];

const TACTILE_ROLES = new Set<SoundRole>([
  "press",
  "toggle",
  "complete",
  "clear",
  "drop",
]);

const UNLOCK_EVENTS = [
  "pointerdown",
  "pointerup",
  "mousedown",
  "keydown",
  "touchend",
  "click",
] as const;

const noop = () => {};

/** Picks a variant in [0, n), uniformly among all indices except `last`. */
export function pickVariant(
  n: number,
  last: number,
  rnd: () => number = Math.random,
): number {
  if (n <= 1) return 0;
  const skip = last >= 0 && last < n;
  const pool = skip ? n - 1 : n;
  let index = Math.min(pool - 1, Math.floor(rnd() * pool));
  if (skip && index >= last) index += 1;
  return index;
}

/** Groups `role` / `role_N` sprite map entries by role in sorted order. */
export function rolesFromMap(
  map: SpriteMap,
): Partial<Record<SoundRole, Slice[]>> {
  const grouped: Partial<Record<SoundRole, Slice[]>> = {};
  for (const name of Object.keys(map).sort()) {
    const role = name.replace(/[_-]\d+$/, "") as SoundRole;
    const raw = map[name];
    if (ROLES.includes(role) && raw && raw.length >= 2) {
      grouped[role] ??= [];
      grouped[role].push([raw[0], raw[1]]);
    }
  }
  return grouped;
}

/**
 * Cooldown tracker:
 * - Same-role repeats are always gated by `roleMs` (150 ms).
 * - Tactile roles (`press`, `toggle`, `complete`, `clear`, `drop`) also share a
 *   short `tactileMs` (80 ms) gate so accidental double-triggers never stack.
 * - Outcome roles (`copy`, `success`, `error`) are not blocked by a preceding
 *   `press` or `toggle` so fast server or clipboard responses still speak.
 */
export function createCooldowns(
  roleMs = ROLE_COOLDOWN_MS,
  tactileMs = TACTILE_COOLDOWN_MS,
) {
  const byRole = new Map<SoundRole, number>();
  let lastTactile = Number.NEGATIVE_INFINITY;
  return {
    canPlay(role: SoundRole, now: number): boolean {
      const prev = byRole.get(role) ?? Number.NEGATIVE_INFINITY;
      if (now - prev < roleMs) return false;
      if (TACTILE_ROLES.has(role) && now - lastTactile < tactileMs) {
        return false;
      }
      return true;
    },
    didPlay(role: SoundRole, now: number): void {
      byRole.set(role, now);
      if (TACTILE_ROLES.has(role)) lastTactile = now;
    },
  };
}

type Voice = { gain: GainNode; source?: AudioBufferSourceNode };
type AudioWindow = Window &
  typeof globalThis & { webkitAudioContext?: typeof AudioContext };

export function createUiSound(options: UiSoundOptions): UiSoundEngine {
  const win = (typeof window !== "undefined" ? window : undefined) as
    | AudioWindow
    | undefined;
  const doc = win?.document;
  const now = () => (win?.performance ? win.performance.now() : Date.now());
  const readEnabled = options.isEnabled ?? (() => getPrefs().sounds);

  let reduced: MediaQueryList | undefined;
  try {
    reduced = win?.matchMedia?.("(prefers-reduced-motion: reduce)");
  } catch {
    reduced = undefined;
  }

  const AC = win && (win.AudioContext || win.webkitAudioContext);
  const roles = rolesFromMap(options.map);
  const cooldowns = createCooldowns();
  const lastVariant: Partial<Record<SoundRole, number>> = {};
  const voices: Voice[] = [];
  const roots = new Set<Document | Element>();

  let ctx: AudioContext | undefined;
  let bus: GainNode | undefined;
  let buffer: AudioBuffer | undefined;
  let loading = false;
  let loadFailed = false;
  let unlocked = false;

  const allowed = () => Boolean(AC) && readEnabled() && !reduced?.matches;
  const audible = () =>
    allowed() && !doc?.hidden && (doc ? doc.hasFocus() : true);

  function silence() {
    if (ctx && bus) {
      try {
        const t = ctx.currentTime;
        bus.gain.cancelScheduledValues(t);
        bus.gain.setTargetAtTime(0, t, 0.004);
      } catch {
        // Context already closed.
      }
    }
    for (const voice of voices) {
      const source = voice.source;
      if (!source) continue;
      voice.source = undefined;
      try {
        source.stop();
      } catch {
        // Already stopped.
      }
      try {
        source.disconnect();
      } catch {
        // Already disconnected.
      }
    }
  }

  function fadeBus() {
    if (!audible()) {
      silence();
      return;
    }
    if (!ctx || !bus) return;
    try {
      const t = ctx.currentTime;
      bus.gain.cancelScheduledValues(t);
      bus.gain.setTargetAtTime(1, t, 0.005);
    } catch {
      // Context already closed.
    }
  }

  function fetchSprite(): Promise<ArrayBuffer> {
    if (options.loadBuffer) return options.loadBuffer();
    return fetch("/sound/zack-ui.wav").then((response) => {
      if (!response.ok) throw new Error(String(response.status));
      return response.arrayBuffer();
    });
  }

  function loadSprite() {
    const context = ctx;
    if (
      buffer ||
      loading ||
      loadFailed ||
      !context ||
      context.state !== "running"
    ) {
      return;
    }
    loading = true;
    fetchSprite()
      .then(
        (bytes) =>
          new Promise<AudioBuffer>((resolve, reject) => {
            const maybePromise = context.decodeAudioData(
              bytes,
              resolve,
              reject,
            ) as Promise<AudioBuffer> | undefined;
            maybePromise?.catch?.(noop);
          }),
      )
      .then(
        (decoded) => {
          buffer = decoded;
          setGestureListeners(false);
        },
        () => {
          // Remember the failed load for this session; do not retry on later gestures.
          loading = false;
          loadFailed = true;
          setGestureListeners(false);
        },
      );
  }

  function startUnlock() {
    if (!allowed() || buffer || loadFailed) return;
    const ua = (
      navigator as Navigator & { userActivation?: { isActive: boolean } }
    ).userActivation;
    if (ua && !ua.isActive) return;
    unlocked = true;
    try {
      if (!ctx && AC) {
        const context = new AC({ latencyHint: "interactive" });
        const master = context.createGain();
        master.gain.value = audible() ? 1 : 0;
        master.connect(context.destination);
        for (let i = 0; i < 2; i += 1) {
          const gain = context.createGain();
          gain.connect(master);
          voices.push({ gain });
        }
        ctx = context;
        bus = master;
      }
      if (!ctx) return;
      if (ctx.state === "running") loadSprite();
      else ctx.resume().then(loadSprite, noop);
    } catch {
      // Stay silent if the browser refuses Web Audio.
    }
  }

  function unlock(event: Event) {
    if (!event.isTrusted) return;
    startUnlock();
  }

  function play(role: SoundRole): boolean {
    try {
      const context = ctx;
      const slices = roles[role];
      if (
        !unlocked ||
        !audible() ||
        !context ||
        context.state !== "running" ||
        !buffer ||
        !slices?.length
      ) {
        return false;
      }
      const t = now();
      if (!cooldowns.canPlay(role, t)) return false;
      const voice = voices.find((candidate) => !candidate.source);
      if (!voice) return false;

      const index = pickVariant(slices.length, lastVariant[role] ?? -1);
      const [offsetMs, durationMs] = slices[index];
      const source = context.createBufferSource();
      source.buffer = buffer;

      const cents = options.detuneCents?.[role] ?? 0;
      if (cents > 0) {
        const shift = (Math.random() * 2 - 1) * cents;
        source.playbackRate.value = 2 ** (shift / 1200);
      }

      voice.gain.gain.value = options.gains[role] ?? 0.08;
      source.connect(voice.gain);
      source.onended = () => {
        if (voice.source === source) voice.source = undefined;
        try {
          source.disconnect();
        } catch {
          // Already disconnected.
        }
      };

      source.start(0, offsetMs / 1000, durationMs / 1000);
      voice.source = source;
      lastVariant[role] = index;
      cooldowns.didPlay(role, t);
      return true;
    } catch {
      return false;
    }
  }

  function onClick(event: Event) {
    if (!event.isTrusted) return;
    const target = event.target as Element | null;
    const element = target?.closest?.("[data-sound]") as Element | null;
    if (!element) return;
    const spec = element.getAttribute("data-sound");
    if (!spec || spec === "none") return;
    if (/^(INPUT|SELECT)$/.test(element.tagName)) return;
    if (element.matches(':disabled,[aria-disabled="true"]')) return;
    if (spec === "press") play("press");
  }

  function onChange(event: Event) {
    if (!event.isTrusted) return;
    const target = event.target as Element | null;
    if (!target?.matches?.('[data-sound="toggle"]')) return;
    if (target.hasAttribute("data-sound-master")) return;
    if (target.matches(':disabled,[aria-disabled="true"]')) return;
    play("toggle");
  }

  function setGestureListeners(on: boolean) {
    if (!doc) return;
    for (const type of UNLOCK_EVENTS) {
      if (on) doc.addEventListener(type, unlock, true);
      else doc.removeEventListener(type, unlock, true);
    }
  }

  const sync = () => {
    fadeBus();
    // Keep preference/focus/visibility sync strictly separate from context start:
    // never create an AudioContext outside a trusted input handler.
    if (allowed() && !buffer && !loadFailed) {
      setGestureListeners(true);
    }
  };

  if (doc) {
    setGestureListeners(true);
    doc.addEventListener("visibilitychange", sync);
    win?.addEventListener("blur", sync);
    win?.addEventListener("focus", sync);
    try {
      reduced?.addEventListener("change", sync);
    } catch {
      // Older Safari: `reduced.matches` is still checked on every play.
    }
  }

  return {
    bind(root?: Document | Element) {
      const target = root ?? doc;
      if (!target) return noop;
      roots.add(target);
      target.addEventListener("click", onClick, true);
      target.addEventListener("change", onChange, true);
      return () => {
        roots.delete(target);
        target.removeEventListener("click", onClick, true);
        target.removeEventListener("change", onChange, true);
      };
    },
    play,
    unlockFromGesture: unlock,
    sync,
    dispose() {
      silence();
      if (doc) {
        setGestureListeners(false);
        doc.removeEventListener("visibilitychange", sync);
      }
      win?.removeEventListener("blur", sync);
      win?.removeEventListener("focus", sync);
      try {
        reduced?.removeEventListener("change", sync);
      } catch {
        // Ignore.
      }
      for (const target of roots) {
        target.removeEventListener("click", onClick, true);
        target.removeEventListener("change", onChange, true);
      }
      roots.clear();
      ctx?.close().catch(noop);
      ctx = undefined;
      bus = undefined;
      buffer = undefined;
    },
  };
}

let singleton: UiSoundEngine | null = null;
let unsubscribePrefs: (() => void) | null = null;

function engine(): UiSoundEngine {
  if (!singleton) {
    singleton = createUiSound({
      map: palette.map,
      gains: palette.gains as Record<SoundRole, number>,
      detuneCents: palette.detuneCents as Record<SoundRole, number>,
      isEnabled: () => getPrefs().sounds,
    });
    unsubscribePrefs = subscribePrefs(() => singleton?.sync());
  }
  return singleton;
}

/** Wires the shared sound engine to the document once (idempotent via cleanup). */
export function bindUiSound(root?: Document | Element): () => void {
  return engine().bind(root);
}

/** Plays a Zack UI cue when sound is enabled, unlocked, focused and off cooldown. */
export function playSound(role: SoundRole): boolean {
  return engine().play(role);
}

/** Unlocks the sound engine directly from a trusted input event (e.g. turning sound back on). */
export function unlockSoundFromGesture(event: Event): void {
  engine().unlockFromGesture(event);
}

/** Plays the short two-part smoked-glass tap after a clipboard write succeeds. */
export function copyTick(): boolean {
  return playSound("copy");
}

/** Plays the warm smoked-glass finish cue when a task is ticked off. */
export function completeTick(): boolean {
  return playSound("complete");
}

/** Tears down the singleton engine (for tests). */
export function disposeUiSound() {
  unsubscribePrefs?.();
  unsubscribePrefs = null;
  singleton?.dispose();
  singleton = null;
}
