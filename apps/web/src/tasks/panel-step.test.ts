import { describe, expect, it } from "vitest";
import { stepFrom } from "./panel-step";

describe("stepFrom: J/K with the panel open follow the view's order", () => {
  // A board: Backlog 15, 39 · To do 40 · In progress 41.
  const order = [15, 39, 40, 41];

  it("goes to the next and previous task, across columns", () => {
    expect(stepFrom(order, 39, 1)).toBe(40);
    expect(stepFrom(order, 40, -1)).toBe(39);
  });

  it("stays at either end", () => {
    expect(stepFrom(order, 41, 1)).toBeUndefined();
    expect(stepFrom(order, 15, -1)).toBeUndefined();
  });

  it("starts from an end when the open task is not in the view", () => {
    expect(stepFrom(order, 99, 1)).toBe(15);
    expect(stepFrom(order, 99, -1)).toBe(41);
  });
});
