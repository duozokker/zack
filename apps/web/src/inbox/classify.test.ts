import { expect, it } from "vitest";
import { isRecord } from "./classify";

it("reads blocker or record from the server's role", () => {
  expect(isRecord({ role: "record" })).toBe(true);
  expect(isRecord({ role: "blocker" })).toBe(false);
});
