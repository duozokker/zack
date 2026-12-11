import { describe, expect, it, vi } from "vitest";
import { pendingText, textFields } from "./Editors";

describe("pendingText", () => {
  it("is the tidied text to write, or null when nothing changed or a title is empty", () => {
    expect(pendingText("Angebot  senden ", "Angebot", false)).toBe(
      "Angebot senden",
    );
    expect(pendingText("Notiz die bleibt\n", "", true)).toBe(
      "Notiz die bleibt",
    );
    expect(pendingText(" Angebot ", "Angebot", false)).toBeNull();
    expect(pendingText("   ", "Angebot", false)).toBeNull();
    expect(pendingText("", "Alt", true)).toBe("");
  });
});

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A panel's title and description; each write waits for the test to answer it. */
function panel() {
  const sent: string[] = [];
  const answers: ((failure?: Error) => void)[] = [];
  const save = vi.fn(
    (text: string) =>
      new Promise<void>((resolve, reject) => {
        sent.push(text);
        answers.push((failure) => (failure ? reject(failure) : resolve()));
      }),
  );
  const failed = vi.fn();
  const fields = textFields(failed);
  fields.field("title", "Angebot", { multiline: false, save });
  fields.field("body", "", { multiline: true, save });
  const draft = (name: string) =>
    fields.field(name, "", { multiline: false, save }).draft;
  return { fields, sent, answers, failed, draft };
}
const tooLong = new Error("Title is too long: 190/120 characters");

describe("text fields of one panel", () => {
  it("an untouched field follows a remote update and writes nothing", async () => {
    const { fields, sent, draft } = panel();
    fields.receive("title", "Angebot (von Mara)");
    expect(draft("title")).toBe("Angebot (von Mara)");
    expect(await fields.flush("title")).toBe(true);
    expect(await fields.leave()).toBe(false);
    expect(sent).toEqual([]);
  });

  it("an edited field keeps its draft when a remote update arrives, and compares with the new base", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "Angebot senden");
    fields.receive("title", "Angebot (von Mara)");
    expect(draft("title")).toBe("Angebot senden");
    // Typed back to the old title: it differs from the server now, so it is written.
    fields.type("title", "Angebot");
    const leaving = fields.leave();
    expect(sent).toEqual(["Angebot"]);
    answers[0]();
    expect(await leaving).toBe(false);
  });

  it("a failed write keeps its draft, whether its echo comes before or after the failure", async () => {
    for (const echoFirst of [true, false]) {
      const { fields, answers, draft } = panel();
      fields.type("title", "Angebot senden");
      void fields.flush("title");
      if (echoFirst) fields.receive("title", "Angebot senden"); // optimistic patch
      answers[0](tooLong);
      await tick();
      if (!echoFirst) fields.receive("title", "Angebot senden"); // a late render of it
      fields.receive("title", "Angebot"); // the rollback
      expect(draft("title")).toBe("Angebot senden");
      expect(fields.edited()).toBe(true);
    }
  });

  it("a successful write followed by the confirmed value leaves the field clean", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "Angebot senden");
    void fields.flush("title");
    fields.receive("title", "Angebot senden"); // optimistic patch
    answers[0]();
    await tick();
    fields.receive("title", "Angebot senden"); // the refetch
    expect(fields.edited()).toBe(false);
    expect(draft("title")).toBe("Angebot senden");
    expect(await fields.leave()).toBe(false);
    expect(sent).toEqual(["Angebot senden"]);
  });

  it("text typed back to the original without a blur: closing writes nothing and asks nothing", async () => {
    const { fields, sent } = panel();
    fields.type("title", "Angebot senden");
    fields.type("title", "Angebot");
    expect(await fields.leave()).toBe(false);
    expect(fields.asking()).toBeNull();
    expect(sent).toEqual([]);
  });

  it("a failed write, then the same text confirmed from elsewhere, then typed back: written", async () => {
    const { fields, sent, answers } = panel();
    fields.type("title", "B");
    const staying = fields.leave(); // offline: fails at once
    fields.receive("title", "B"); // optimistic patch
    answers[0](new Error("No connection"));
    await tick();
    fields.receive("title", "Angebot"); // the rollback
    fields.stay();
    expect(await staying).toBe(true);
    fields.receive("title", "B"); // another session saved B
    fields.type("title", "Angebot");
    const leaving = fields.leave();
    expect(sent).toEqual(["B", "Angebot"]);
    answers[1]();
    expect(await leaving).toBe(false);
  });

  it("a newer value received while a write is out survives its late answer", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "B");
    void fields.flush("title");
    fields.receive("title", "B"); // optimistic patch
    fields.receive("title", "C"); // another session saved C after B; a refetch
    answers[0](); // the late answer to B; its refetch brings C again: no change
    await tick();
    expect(draft("title")).toBe("C");
    expect(fields.edited()).toBe(false);
    fields.type("title", "D");
    fields.type("title", "B");
    const leaving = fields.leave();
    expect(sent).toEqual(["B", "B"]);
    answers[1]();
    expect(await leaving).toBe(false);
  });

  it("a refetch while a write is out does not replace text typed meanwhile", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "B");
    void fields.flush("title");
    fields.receive("title", "B"); // optimistic patch
    fields.type("title", "Angebot"); // typed back while B is out
    fields.receive("title", "C"); // a refetch
    expect(draft("title")).toBe("Angebot");
    answers[0]();
    await tick();
    const leaving = fields.leave();
    expect(sent).toEqual(["B", "Angebot"]);
    answers[1]();
    expect(await leaving).toBe(false);
  });

  it("a flush of the same text while it is being written sends it once", async () => {
    const { fields, sent, answers } = panel();
    fields.type("title", "Angebot senden");
    const first = fields.flush("title");
    const second = fields.flush("title");
    answers[0]();
    expect(await Promise.all([first, second])).toEqual([true, true]);
    expect(sent).toEqual(["Angebot senden"]);
  });

  it("newer text typed meanwhile is sent once more, after that write", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "Angebot senden");
    const first = fields.flush("title");
    fields.type("title", "Angebot senden bis Freitag");
    const second = fields.flush("title");
    const third = fields.flush("title");
    expect(sent).toHaveLength(1);
    answers[0]();
    await tick();
    expect(sent).toEqual(["Angebot senden", "Angebot senden bis Freitag"]);
    answers[1]();
    expect(await Promise.all([first, second, third])).toEqual([
      true,
      true,
      true,
    ]);
    expect(draft("title")).toBe("Angebot senden bis Freitag");
  });

  it("a follow-up is not sent when the text is back to the one just answered", async () => {
    const { fields, sent, answers } = panel();
    fields.type("title", "B");
    void fields.flush("title");
    fields.type("title", "C");
    const queued = fields.flush("title");
    fields.type("title", "B");
    void fields.flush("title");
    answers[0](tooLong);
    expect(await queued).toBe(false);
    expect(sent).toEqual(["B"]);
  });

  it("the same, with the optimistic echo of B: the follow-up does not drop the draft", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "B");
    void fields.flush("title");
    fields.receive("title", "B"); // optimistic patch
    fields.type("title", "C");
    const queued = fields.flush("title");
    fields.type("title", "B");
    void fields.flush("title");
    answers[0](tooLong);
    expect(await queued).toBe(false);
    fields.receive("title", "Angebot"); // the rollback
    expect(draft("title")).toBe("B");
    expect(fields.edited()).toBe(true);
    expect(sent).toEqual(["B"]);
  });

  it("text typed into the other field while leaving waits is saved before letting go", async () => {
    const { fields, sent, answers } = panel();
    fields.type("title", "Angebot senden");
    const leaving = fields.leave(); // the title save is slow
    fields.type("body", "Notiz"); // meanwhile, in the description
    answers[0]();
    await tick();
    expect(sent).toEqual(["Angebot senden", "Notiz"]);
    answers[1](tooLong);
    await tick();
    expect(fields.asking()?.reason).toBe(tooLong);
    fields.stay();
    expect(await leaving).toBe(true);

    const again = fields.leave();
    answers[2]();
    expect(await again).toBe(false);
  });

  it("two failed fields ask once; Stay keeps both, Discard clears both and nothing is sent after", async () => {
    const { fields, sent, answers, failed, draft } = panel();
    fields.type("title", "x".repeat(190));
    fields.type("body", "Notiz");
    const staying = fields.leave();
    answers[0](tooLong);
    answers[1](tooLong);
    await tick();
    expect(failed).toHaveBeenCalledTimes(2); // once per failed write
    expect(fields.asking()?.reason).toBe(tooLong);
    fields.stay();
    expect(await staying).toBe(true);
    expect(fields.asking()).toBeNull();
    expect([draft("title"), draft("body")]).toEqual(["x".repeat(190), "Notiz"]);

    const leaving = fields.leave();
    answers[2](tooLong);
    answers[3](tooLong);
    await tick();
    fields.discard();
    expect(await leaving).toBe(false);
    expect([draft("title"), draft("body")]).toEqual(["Angebot", ""]);
    expect(await fields.flush("title")).toBe(true);
    expect(sent).toHaveLength(4);
  });

  it("a second attempt to leave while a write is out asks at once", async () => {
    const { fields, answers } = panel();
    fields.type("title", "Angebot senden");
    const first = fields.leave();
    const second = fields.leave();
    expect(fields.asking()?.reason).toBeNull(); // still on its way
    fields.stay();
    expect(await second).toBe(true);
    answers[0]();
    // The person chose to stay: the first attempt does not leave either.
    expect(await first).toBe(true);
  });

  it("a write that answers after a discard changes nothing and sends no follow-up", async () => {
    const { fields, sent, answers, draft } = panel();
    fields.type("title", "Angebot senden");
    const leaving = fields.leave();
    fields.type("title", "Angebot senden bis Freitag");
    void fields.flush("title"); // a follow-up waits for the first write
    void fields.leave(); // asks at once
    fields.discard();
    answers[0]();
    await tick();
    expect(sent).toEqual(["Angebot senden"]);
    expect(draft("title")).toBe("Angebot");
    expect(await leaving).toBe(true);
  });
});
