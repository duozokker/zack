import { expect, it } from "vitest";
import {
  actionLabel,
  describeChanges,
  describeOp,
} from "../src/agent/labels.ts";

// Which language a label comes out in; the wording itself lives in the catalogue.
it("words an action label in the language it is asked for", () => {
  const input = { id: 12, status: "doing" };
  expect(describeOp("task.status", input, "de")).toBe("Z-12 → in Arbeit");
  expect(describeOp("task.status", input, "en")).toBe("Z-12 → in progress");
  expect(describeOp("task.list", { assignee: "toni" }, "de")).not.toBe(
    describeOp("task.list", { assignee: "toni" }, "en"),
  );
  // An operation without a label stays its name in both.
  expect(describeOp("unknown.op", {}, "en")).toBe("unknown.op");
  expect(describeOp("unknown.op", {}, "de")).toBe("unknown.op");
});

it("labels the values a click writes in the requested language", () => {
  const input = { id: 7, status: "review", assignee: null };
  const de = describeChanges("task.update", input, "de").detail.split("\n");
  const en = describeChanges("task.update", input, "en").detail.split("\n");
  expect(de).toHaveLength(3);
  expect(en).toHaveLength(3);
  expect(de[1]).toBe("Status: zur Freigabe");
  expect(en[1]).toBe("Status: awaiting approval");
  expect(de[2]).not.toBe(en[2]);
});

it("builds Zack's own action labels for the card and keeps what a person wrote", () => {
  const done = { id: "r1", reply: "Erledigt" };
  const read = { id: 7, answer: "Gelesen" };
  const [z42, closed, answered] = [
    { id: 42 },
    "Z-42 abgeschlossen",
    "Antwort: Erledigt",
  ];
  for (const [kind, op, input, label, shown, builtIn] of [
    // A draft's title, an option a person wrote, a typed answer: verbatim.
    ["draft", "task.approve", z42, closed, closed],
    ["inbox", "request.answer", done, answered, "Answer: Erledigt"],
    ["inbox", "task.answer", read, "Antwort: Gelesen", "Answer: Gelesen"],
    // Zack's own labels are built again from the action.
    ["inbox", "task.approve", z42, closed, "Z-42 completed"],
    ["inbox", "inbox.clear", { id: "i1" }, "Gelesen", "Read"],
    ["inbox", "request.answer", done, answered, "Answer: Done", true],
  ] as const)
    expect(actionLabel({ kind, op, input, label }, "en", builtIn)).toBe(shown);
});
