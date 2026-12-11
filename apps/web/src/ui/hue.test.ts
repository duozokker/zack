import { projectColors } from "@zack/core/project-identity";
import { describe, expect, it } from "vitest";
import { projectHues } from "./hue";

const [violet, cyan, pink] = projectColors;

describe("projectHues", () => {
  it("keeps a chosen colour", () => {
    const hues = projectHues([{ id: "a", color: pink, tier: "firma" }]);
    expect(hues.get("a")).toBe(pink);
  });

  it("gives imported projects distinct beads in rail order", () => {
    // List order mixes areas; the rail shows firma first, then beratung.
    const list = [
      { id: "b1", color: null, tier: "beratung" },
      { id: "f1", color: null, tier: "firma" },
      { id: "b2", color: null, tier: "beratung" },
      { id: "f2", color: null, tier: "firma" },
    ];
    const hues = projectHues(list);
    expect(hues.get("f1")).toBe(violet);
    expect(hues.get("f2")).toBe(cyan);
    expect(new Set(hues.values()).size).toBe(4);
    expect(projectHues([...list].reverse()).get("f1")).toBe(cyan);
  });

  it("never repeats the neighbour's bead, even with more projects than beads", () => {
    const list = Array.from({ length: 25 }, (_, i) => ({
      id: `p${i}`,
      color: i === 10 ? violet : null,
      tier: "beratung",
    }));
    const hues = projectHues(list);
    for (let i = 1; i < list.length; i++)
      expect(hues.get(`p${i}`)).not.toBe(hues.get(`p${i - 1}`));
    expect(hues.get("p10")).toBe(violet);
  });

  it("avoids a chosen colour right below", () => {
    const list = [
      { id: "x", color: null, tier: "produkt" },
      { id: "y", color: cyan, tier: "produkt" },
      { id: "z", color: null, tier: "produkt" },
    ];
    // x sits right above the chosen cyan, so it avoids it.
    expect(projectHues(list).get("x")).not.toBe(cyan);
  });

  it("shades a subproject from its parent", () => {
    const hues = projectHues([
      { id: "p", color: pink, tier: "firma" },
      { id: "c", color: null, parentId: "p", tier: "firma" },
    ]);
    expect(hues.get("c")).toContain(pink);
  });
});
