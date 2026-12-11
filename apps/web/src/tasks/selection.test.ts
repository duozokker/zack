import { expect, it } from "vitest";
import { applyBatch, currentJob } from "./batch";
import { emptySelection, selectTask } from "./selection";

it("keeps an anchor while extending and shrinking across groups", () => {
  let state = emptySelection;
  for (const [gesture, id, expected] of [
    ["open", 4, []],
    ["range", 7, [4, 2, 7]],
    ["range", 2, [4, 2]],
    ["toggle", 4, [2]],
    ["all", 2, [4, 2, 7, 9]],
  ] as const) {
    state = selectTask(state, [4, 2, 7, 9], id, gesture);
    expect(state.ids).toEqual(expected);
  }
  expect(selectTask(state, [9, 4], 4, "toggle").ids).toEqual([9]);
});

it("skips unchanged plans and records only successful changes, including assignment, status and expiry", async () => {
  const day = "2026-12-10";
  const current = {
    status: "todo" as const,
    plannedOn: day,
    assignee: "toni",
  };
  const rows = [
    current,
    current,
    { ...current, assignee: null },
    { ...current, status: "backlog" as const },
    { ...current, expiresAt: day },
    { ...current, plannedOn: null },
    { ...current, plannedOn: null },
  ];
  const sent: number[] = [];
  const jobs = rows.map((_, num) =>
    currentJob(
      num,
      (id) => rows[id],
      "gone",
      () => ({ name: "todo.plan", input: { id: num, on: day } }),
    ),
  );
  const result = await applyBatch(jobs, async (op) => {
    if (op.name !== "todo.plan") throw Error("unexpected operation");
    const id = Number(op.input.id);
    sent.push(id);
    if (id === 5) throw Error("permission denied");
    return { events: id === 6 ? [] : [String(id)] };
  });
  expect(sent).toEqual([2, 3, 4, 5, 6]);
  expect(result.changed).toEqual([2, 3, 4]);
  expect(result.events).toEqual(["2", "3", "4"]);
  expect(result.failures.map((failure) => failure.num)).toEqual([5]);
});
