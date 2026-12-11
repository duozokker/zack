import { it } from "vitest";
import { budgetFailures, measureDefaults } from "./simplicity-budget";

it("keeps the default workspace within its simplicity budget", async () => {
  const failures = budgetFailures(await measureDefaults());
  if (failures.length) throw new Error(failures.join("\n\n"));
}, 20_000);
