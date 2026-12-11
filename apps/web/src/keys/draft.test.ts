import { describe, expect, it } from "vitest";
import {
  choose,
  type Draft,
  dismiss,
  draftFrom,
  type Entry,
  endSave,
  holds,
  newestRead,
  notAdding,
  saveDraft,
  show,
  startSave,
  type Target,
  tick,
} from "./draft";
import type { Bundle } from "./model";
import type { Saved } from "./save";

/** A collection that records every write and can fail an overwrite. */
function collection(existing: string[] = []) {
  const writes: { entries: Entry[]; overwrite: boolean }[] = [];
  const state = { failOverwrite: false };
  const target: Target = {
    bundle: "personal",
    has: (name) => existing.includes(name),
    write: async (entries, overwrite) => {
      if (overwrite && state.failOverwrite) throw new Error("offline");
      writes.push({ entries, overwrite });
    },
  };
  return { target, writes, state };
}

const draft = (text: string) => draftFrom(text) as Draft;

describe("the add-keys draft", () => {
  it("saves the names and values of the draft Save was pressed on", async () => {
    const { target, writes } = collection();
    const shown = draft("FIXTURE_A=example-a\nFIXTURE_B=example-b");
    await saveDraft(shown, target, new Map(), "en");
    expect(writes).toEqual([
      {
        entries: [
          { name: "FIXTURE_A", credential: "example-a" },
          { name: "FIXTURE_B", credential: "example-b" },
        ],
        overwrite: false,
      },
    ]);
  });

  it("lets only the newest read of a dropped file become the draft", async () => {
    const later = (text: string, ms: number) =>
      Object.assign(new File([text], ".env"), {
        arrayBuffer: () =>
          new Promise<ArrayBuffer>((done) =>
            setTimeout(() => done(new Blob([text]).arrayBuffer()), ms),
          ),
      });
    const reads = newestRead();
    const first = reads.read(later("FIXTURE_A=example\n", 30));
    const second = reads.read(later("FIXTURE_B=example\n", 5));
    expect(await first).toBeNull();
    expect(((await second) as Draft).preview?.names).toEqual(["FIXTURE_B"]);
    // A paste, a Save or closing makes a running read stale.
    const third = reads.read(later("FIXTURE_C=example\n", 5));
    reads.stale();
    expect(await third).toBeNull();
  });

  it("stays open and unchanged while saving, and as it was after a failure", () => {
    const pressed = choose(
      draft("FIXTURE_KEY=example\nFIXTURE_NEW=example"),
      "FIXTURE_KEY",
      true,
    );
    const saving = startSave(show(notAdding, pressed));
    // Close, Escape, the backdrop, a tick and a drop change nothing.
    expect(dismiss(saving)).toBe(saving);
    expect(tick(saving, "FIXTURE_KEY", false)).toBe(saving);
    expect(show(saving, draft("FIXTURE_KEY=example-2"))).toBe(saving);
    // A failed Save leaves the same draft, ticks included, for the retry;
    // the form around it (collection, error) is never remounted.
    const failed = endSave(saving, false);
    expect(failed).toEqual({ shown: pressed, saving: false });
    expect(failed.shown?.preview?.replace).toEqual(["FIXTURE_KEY"]);
    expect(endSave(saving, true)).toBe(notAdding);
  });

  it("writes an empty slot without a tick after a save that stopped halfway", async () => {
    // The collection was made with both names, then the import failed:
    // the overview lists them without a value (version 0).
    const made = {
      keys: [
        { name: "FIXTURE_A", version: 0 },
        { name: "FIXTURE_B", version: 0 },
      ],
    } as unknown as Bundle;
    const { target, writes } = collection();
    const pressed = draft("FIXTURE_A=example\nFIXTURE_B=example\n");
    target.has = (name) => holds(made, name);
    await saveDraft(pressed, target, new Map(), "en");
    expect(writes).toEqual([
      {
        entries: [
          { name: "FIXTURE_A", credential: "example" },
          { name: "FIXTURE_B", credential: "example" },
        ],
        overwrite: false,
      },
    ]);
  });

  it("writes a new drop's values after a save that stopped halfway", async () => {
    const { target, writes, state } = collection(["FIXTURE_OLD"]);
    const saved: Saved = new Map();
    state.failOverwrite = true;
    const first = choose(
      draft("FIXTURE_NEW=example-1\nFIXTURE_OLD=example-1"),
      "FIXTURE_OLD",
      true,
    );
    await expect(saveDraft(first, target, saved, "en")).rejects.toThrow(
      /offline/,
    );
    expect(writes).toHaveLength(1);
    state.failOverwrite = false;
    // The same names, dropped again with other values.
    const second = choose(
      draft("FIXTURE_NEW=example-2\nFIXTURE_OLD=example-2"),
      "FIXTURE_OLD",
      true,
    );
    await saveDraft(second, target, saved, "en");
    expect(writes.slice(1)).toEqual([
      {
        entries: [{ name: "FIXTURE_NEW", credential: "example-2" }],
        overwrite: false,
      },
      {
        entries: [{ name: "FIXTURE_OLD", credential: "example-2" }],
        overwrite: true,
      },
    ]);
    // A retry of the first draft still continues where it stopped.
    await saveDraft(first, target, saved, "en");
    expect(writes.slice(3)).toEqual([
      {
        entries: [{ name: "FIXTURE_OLD", credential: "example-1" }],
        overwrite: true,
      },
    ]);
  });
});
