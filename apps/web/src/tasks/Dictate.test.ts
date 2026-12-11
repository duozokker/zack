import { describe, expect, it } from "vitest";
import { insertDictation } from "./Dictate";

describe("insertDictation", () => {
  it("puts words at the caret with one space on each side", () => {
    expect(insertDictation("Kunde anrufen", "wegen Angebot", 6, 6)).toEqual({
      value: "Kunde wegen Angebot anrufen",
      caret: 19,
    });
    expect(insertDictation("", " Hallo ")).toEqual({
      value: "Hallo",
      caret: 5,
    });
    expect(insertDictation("Notiz:", "alles gut")).toEqual({
      value: "Notiz: alles gut",
      caret: 16,
    });
  });

  it("replaces a selection and keeps punctuation tight", () => {
    expect(insertDictation("Bis X.", "Freitag", 4, 5)).toEqual({
      value: "Bis Freitag.",
      caret: 11,
    });
  });
});
