import { describe, expect, it } from "vitest";
import { parseAlleSearch, toTaskFilter } from "./filters";

describe("list filters", () => {
  it("maps who made it, blocked and the order to task.list", () => {
    expect(
      toTaskFilter({
        wer: "toni",
        urheber: "agent",
        blockiert: true,
        ordnung: "faellig",
      }),
    ).toMatchObject({
      assignee: "toni",
      creatorKind: "agent",
      blocked: true,
      sort: "due",
    });
    expect(toTaskFilter({ urheber: "mensch" }).creatorKind).toBe("human");
    expect(toTaskFilter({ ordnung: "geaendert" }).sort).toBe("changed");
    expect(toTaskFilter({}).sort).toBeUndefined();
  });

  it("keeps only valid values from the address or from storage", () => {
    expect(
      parseAlleSearch({
        urheber: "roboter",
        ordnung: "zufall",
        blockiert: "1",
        wer: "toni",
      }),
    ).toEqual({ blockiert: true, wer: "toni" });
  });
});
