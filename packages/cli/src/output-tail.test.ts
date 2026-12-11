import { expect, it } from "vitest";
import { outputTail } from "./output-tail.ts";

it("keeps actual recent output and hides split credentials, control codes and old lines", () => {
  const tail = outputTail(["fixture-runner-secret"]);
  tail.append("stdout", "old log\n".repeat(2000));
  tail.append("stdout", "\u001b[33mfixture-runner-");
  expect(tail.text()).not.toContain("fixture-runner-");
  tail.append("stdout", "secret\u001b[0m\nlast real stdout");
  tail.append(
    "stderr",
    "\nBearer fixture-authentication-token\nuseful failure\n",
  );
  const final = tail.text(true);
  expect(final?.length).toBeLessThanOrEqual(2000);
  expect(final).toContain("last real stdout");
  expect(final).toContain("useful failure");
  expect(final).not.toContain("fixture");
  expect(final).not.toContain("\u001b");
});
