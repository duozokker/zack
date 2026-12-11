import { describe, expect, it } from "vitest";
import { createInlineDraft } from "./draft";

/** A save the test settles by hand, like a slow or failing network. */
function slowSave() {
  const calls: { text: string; ok: () => void; fail: (m: string) => void }[] =
    [];
  const save = (text: string) =>
    new Promise<void>((resolve, reject) => {
      calls.push({ text, ok: resolve, fail: (m) => reject(new Error(m)) });
    });
  return { calls, save };
}
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const make = (save: (text: string) => Promise<unknown>) =>
  createInlineDraft(() => ({
    save,
    describe: (failure) =>
      `${(failure as Error).message} Versuche es noch einmal.`,
  }));

describe("inline draft", () => {
  it("writes nothing when the text is unchanged and keeps its line breaks", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("Zeile eins\nZeile zwei");
    expect(draft.get().draft).toBe("Zeile eins\nZeile zwei");
    draft.submit();
    expect(calls).toHaveLength(0);
    expect(draft.get().draft).toBeNull();
  });

  it("keeps text typed while the save runs and sends one request", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("alt");
    draft.change("Erster");
    draft.submit();
    draft.change("Erster und mehr");
    draft.submit(); // Enter again, or leaving the field: waits
    expect(calls.map((c) => c.text)).toEqual(["Erster"]);
    calls[0]?.ok();
    await tick();
    // The first save finished, but the editor holds newer text: still open,
    // and the waiting submit sends it.
    expect(draft.get().draft).toBe("Erster und mehr");
    expect(calls.map((c) => c.text)).toEqual(["Erster", "Erster und mehr"]);
    calls[1]?.ok();
    await tick();
    expect(draft.get().draft).toBeNull();
  });

  it("does not send the same update twice for Enter followed by blur", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("alt");
    draft.change("neu");
    draft.submit();
    draft.submit();
    calls[0]?.ok();
    await tick();
    expect(calls).toHaveLength(1);
    expect(draft.get().draft).toBeNull();
  });

  it("closes only if the saved text is still the current one", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("alt");
    draft.change("A");
    draft.submit();
    draft.change("AB"); // typed, not submitted
    calls[0]?.ok();
    await tick();
    expect(draft.get()).toMatchObject({ draft: "AB", saving: false });
    expect(calls).toHaveLength(1);
  });

  it("keeps the newer draft when the first save fails", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("alt");
    draft.change("Erster Versuch");
    draft.submit();
    draft.change("Zweiter Entwurf");
    calls[0]?.fail("Kaputt.");
    await tick();
    expect(draft.get().draft).toBe("Zweiter Entwurf");
    expect(draft.get().error).toBe("Kaputt. Versuche es noch einmal.");
    draft.change("Zweiter Entwurf!");
    expect(draft.get().error).toBeNull();
  });

  it("retries the same text after a failure", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("alt");
    draft.change("neu");
    draft.submit();
    calls[0]?.fail("Kaputt.");
    await tick();
    draft.submit();
    expect(calls.map((c) => c.text)).toEqual(["neu", "neu"]);
  });

  it("ignores a late answer after the editor was cancelled or reopened", async () => {
    const { calls, save } = slowSave();
    const draft = make(save);
    draft.open("alt");
    draft.change("neu");
    draft.submit();
    draft.cancel();
    draft.open("alt");
    draft.change("anderes");
    calls[0]?.fail("Kaputt.");
    await tick();
    expect(draft.get()).toMatchObject({ draft: "anderes", error: null });
  });
});
