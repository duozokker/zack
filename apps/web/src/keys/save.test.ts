import { expect, it, vi } from "vitest";
import { type Saved, saveSteps } from "./save";

it("continues a partly saved form where it failed and says what was saved", async () => {
  const saved: Saved = new Map();
  const create = vi.fn(async () => {});
  let fail = true;
  const set = vi.fn(async () => {
    if (fail) throw new Error("Ein Wert darf höchstens 8192 Bytes lang sein.");
  });
  const steps = [
    { id: "create:neu", done: "Sammlung „neu“ angelegt", run: create },
    { id: "set:NEW_KEY", done: "NEW_KEY gespeichert", run: set },
  ];
  await expect(saveSteps(steps, saved, "de")).rejects.toThrow(
    "Schon erledigt: Sammlung „neu“ angelegt. Ein Wert darf höchstens 8192 Bytes lang sein.",
  );
  fail = false;
  await saveSteps(steps, saved, "de");
  // The collection is not created twice, which would conflict.
  expect(create).toHaveBeenCalledTimes(1);
  expect(set).toHaveBeenCalledTimes(2);
  expect([...saved.keys()]).toEqual(["create:neu", "set:NEW_KEY"]);
});
