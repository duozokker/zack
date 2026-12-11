import { afterEach, describe, expect, it, vi } from "vitest";
import { getPrefs, parseStoredPrefs, resetPrefsCache } from "./prefs";
import {
  createCooldowns,
  pickVariant,
  ROLE_COOLDOWN_MS,
  rolesFromMap,
  TACTILE_COOLDOWN_MS,
} from "./sound";
import palette from "./sound-palette.json";

describe("UI sound preferences", () => {
  it("defaults to sounds enabled on fresh devices", () => {
    expect(parseStoredPrefs(null)).toEqual({ sounds: true });
    expect(parseStoredPrefs("{}")).toEqual({ sounds: true });
    expect(parseStoredPrefs("not-json")).toEqual({ sounds: true });
  });

  it("respects explicit sounds boolean", () => {
    expect(parseStoredPrefs(JSON.stringify({ sounds: false }))).toEqual({
      sounds: false,
    });
    expect(parseStoredPrefs(JSON.stringify({ sounds: true }))).toEqual({
      sounds: true,
    });
  });

  it("migrates any legacy copy opt-out to muted even when completeSound was on", () => {
    expect(
      parseStoredPrefs(
        JSON.stringify({ completeSound: false, muteCopyTick: true }),
      ),
    ).toEqual({ sounds: false });
    expect(
      parseStoredPrefs(
        JSON.stringify({ completeSound: true, muteCopyTick: true }),
      ),
    ).toEqual({ sounds: false });
    expect(
      parseStoredPrefs(
        JSON.stringify({ completeSound: false, muteCopyTick: false }),
      ),
    ).toEqual({ sounds: true });
  });
});

describe("UI sound preference migration", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    resetPrefsCache();
  });

  it("keeps a legacy mute when persisting the migration fails", () => {
    vi.stubGlobal("window", { addEventListener: () => {} });
    vi.stubGlobal("localStorage", {
      getItem: () =>
        JSON.stringify({ completeSound: true, muteCopyTick: true }),
      setItem: () => {
        throw new Error("quota");
      },
    });
    resetPrefsCache();
    expect(getPrefs()).toEqual({ sounds: false });
  });
});

describe("UI sound palette & engine helpers", () => {
  it("maps every role from the shipped palette", () => {
    const roles = rolesFromMap(palette.map);
    expect(roles.press).toHaveLength(2);
    expect(roles.toggle).toHaveLength(1);
    expect(roles.complete).toHaveLength(2);
    expect(roles.clear).toHaveLength(2);
    expect(roles.drop).toHaveLength(1);
    expect(roles.copy).toHaveLength(1);
    expect(roles.success).toHaveLength(1);
    expect(roles.error).toHaveLength(1);
  });

  it("never repeats the immediately previous variant when n > 1", () => {
    for (let last = 0; last < 3; last += 1) {
      for (const sample of [0, 0.25, 0.5, 0.75, 0.999]) {
        const picked = pickVariant(3, last, () => sample);
        expect(picked).not.toBe(last);
        expect(picked).toBeGreaterThanOrEqual(0);
        expect(picked).toBeLessThan(3);
      }
    }
    expect(pickVariant(1, 0)).toBe(0);
  });

  it("enforces same-role cooldown and tactile spacing while allowing outcome cues", () => {
    const cd = createCooldowns();
    expect(cd.canPlay("press", 1000)).toBe(true);
    cd.didPlay("press", 1000);

    // Same role blocked until ROLE_COOLDOWN_MS
    expect(cd.canPlay("press", 1000 + ROLE_COOLDOWN_MS - 1)).toBe(false);
    expect(cd.canPlay("press", 1000 + ROLE_COOLDOWN_MS)).toBe(true);

    // Another tactile role blocked until TACTILE_COOLDOWN_MS
    expect(cd.canPlay("toggle", 1000 + TACTILE_COOLDOWN_MS - 1)).toBe(false);
    expect(cd.canPlay("toggle", 1000 + TACTILE_COOLDOWN_MS)).toBe(true);

    // Outcome cues (success, error, copy) can follow a press right away
    expect(cd.canPlay("success", 1015)).toBe(true);
    cd.didPlay("success", 1015);
    expect(cd.canPlay("success", 1015 + ROLE_COOLDOWN_MS - 1)).toBe(false);
    expect(cd.canPlay("success", 1015 + ROLE_COOLDOWN_MS)).toBe(true);
  });
});
