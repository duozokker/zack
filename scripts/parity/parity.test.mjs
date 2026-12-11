import { expect, it } from "vitest";
import { optionalParity } from "./areas.mjs";
import { compare } from "./compare.mjs";

it("keeps the web and desktop interfaces in step", () => {
  expect(compare().errors).toEqual([]);
});

it("counts core, Wiki and agent execution differences and skips areas off by default", () => {
  for (const id of [
    "route /ideen/$ref",
    "shortcut time.toggle @ shift+t",
    "command find asset",
  ])
    expect(optionalParity(id), id).toBe(true);
  for (const id of [
    "operation worker.list",
    "operation routine.update",
    "operation request.handoff",
    "operation doc.get",
    "route /wiki",
    "settings Bereiche",
  ])
    expect(optionalParity(id), id).toBe(false);
});
