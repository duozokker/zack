import { expect, it, vi } from "vitest";
import type { Project } from "../tasks/model";
import { canLiftProject, planPlacement, savePlacement } from "./placement";

it("refuses self, cycles and a third level", () => {
  const root = { id: "root", parentId: null } as Project;
  const child = { id: "child", parentId: "root" } as Project;
  const other = { id: "other", parentId: null } as Project;
  const list = [root, child, other];
  for (const [a, b] of [
    [root, root],
    [root, child],
    [root, other],
    [other, child],
  ] as const)
    expect(planPlacement(list, a, b, "inside").refused).toBe(
      "webProjects.moveDepth",
    );
});
it("refuses a second project until the first write settles", async () => {
  const wait = Promise.withResolvers<undefined>();
  const first = savePlacement(() => wait.promise);
  const second = vi.fn(async () => undefined);
  expect(canLiftProject("other")).toBe(false);
  await savePlacement(second);
  expect(second).not.toHaveBeenCalled();
  wait.resolve(undefined);
  await first;
  expect(canLiftProject("other")).toBe(true);
});

it("clears product focus in the visible row and write when moving to another tier", () => {
  const product = {
    id: "product",
    slug: "product",
    parentId: null,
    tier: "produkt",
    focus: "sales",
  } as Project;
  const company = {
    id: "company",
    slug: "company",
    parentId: null,
    tier: "firma",
  } as Project;
  const plan = planPlacement([product, company], product, company, "inside");
  expect(plan.input).toMatchObject({
    tier: "firma",
    focus: null,
    parent: "company",
  });
  expect(plan.ordered?.find((p) => p.id === product.id)).toMatchObject({
    tier: "firma",
    focus: null,
    parentId: company.id,
  });
});
