import { describe, expect, it } from "vitest";
import { type IdeaListItem, ideasForView, verdict } from "./model";

const sample = (overrides: Partial<IdeaListItem>): IdeaListItem => ({
  id: "00000000-0000-4000-8000-000000000001",
  num: 1,
  title: "Aktive Idee",
  summary: null,
  stage: "funke",
  draft: false,
  owner: "toni",
  ownerName: "Toni Hartwig",
  creator: "toni",
  creatorKind: "human",
  project: null,
  projectName: null,
  tags: [],
  decisionReason: null,
  decisionLearning: null,
  revisitTrigger: null,
  revisitOn: null,
  decidedAt: null,
  archivedAt: null,
  createdAt: "2026-12-08T10:00:00.000Z",
  updatedAt: "2026-12-08T10:00:00.000Z",
  votes: 0,
  myVote: false,
  avgWert: null,
  avgAufwand: null,
  avgSicherheit: null,
  ratingsCount: 0,
  myRating: null,
  evidence: { total: 0, einsatz: 0, meinung: 0, supports: 0, contradicts: 0 },
  runningExperiments: 0,
  overdueExperiments: 0,
  riskiestAssumption: null,
  ...overrides,
});

describe("Ideen views", () => {
  it("passes archive-inclusive ideas to Archiv while keeping active views unarchived", () => {
    const active = sample({ num: 1, archivedAt: null });
    const archived = sample({
      id: "00000000-0000-4000-8000-000000000002",
      num: 2,
      title: "Archivierte Idee",
      archivedAt: "2026-12-08T12:00:00.000Z",
    });

    expect(ideasForView("archiv", [active], [active, archived])).toEqual([
      active,
      archived,
    ]);
    expect(ideasForView("wand", [active], [active, archived])).toEqual([
      active,
    ]);
    expect(ideasForView("pipeline", [active], [active, archived])).toEqual([
      active,
    ]);
  });
});

describe("verdict", () => {
  /** Einsatz for/against, opinion for/against, and evidence without a side. */
  const say = (
    realFor: number,
    realAgainst: number,
    opinionFor: number,
    opinionAgainst: number,
    neutral = 0,
  ) =>
    verdict(
      {
        einsatz: realFor + realAgainst,
        meinung: opinionFor + opinionAgainst + neutral,
        supports: realFor + opinionFor,
        contradicts: realAgainst + opinionAgainst,
        einsatzSupports: realFor,
        einsatzContradicts: realAgainst,
      },
      "de",
    );

  it.each([
    ["nothing", say(0, 0, 0, 0), "Noch nichts belegt."],
    ["Einsatz for", say(1, 0, 0, 0), "Spricht dafür, mit echtem Einsatz."],
    [
      "Einsatz against",
      say(0, 1, 0, 0),
      "Spricht dagegen, mit echtem Einsatz.",
    ],
    [
      "Einsatz both ways",
      say(1, 1, 0, 0),
      "Echter Einsatz hält sich die Waage.",
    ],
    [
      "Einsatz mostly for",
      say(2, 1, 0, 0),
      "Echter Einsatz spricht überwiegend dafür.",
    ],
    [
      "Einsatz mostly against",
      say(1, 2, 3, 0),
      "Echter Einsatz spricht überwiegend dagegen.",
    ],
    ["opinions for", say(0, 0, 2, 0), "Spricht dafür, bisher nur als Meinung."],
    [
      "opinions against",
      say(0, 0, 0, 2),
      "Spricht eher dagegen, bisher nur als Meinung.",
    ],
    ["opinions tied", say(0, 0, 1, 1), "Noch unentschieden."],
    [
      "only evidence without a side",
      say(0, 0, 0, 0, 2),
      "Noch kein klares Urteil.",
    ],
    // The reviewed case: two opinions for, one real commitment against.
    [
      "opinions for, Einsatz against",
      say(0, 1, 2, 0),
      "Echter Einsatz spricht dagegen, Meinungen dafür.",
    ],
    [
      "Einsatz for, opinions against",
      say(1, 0, 0, 2),
      "Echter Einsatz spricht dafür, Meinungen dagegen.",
    ],
    [
      "Einsatz for, opinions for",
      say(1, 0, 2, 0),
      "Spricht dafür, mit echtem Einsatz.",
    ],
    [
      "Einsatz against, opinions against",
      say(0, 1, 0, 2),
      "Spricht dagegen, mit echtem Einsatz.",
    ],
  ])("%s", (_name, result, headline) => {
    expect(result.headline).toBe(headline);
  });

  it("never claims more than its evidence, for every small combination", () => {
    const range = [0, 1, 2];
    for (const rf of range)
      for (const ra of range)
        for (const of_ of range)
          for (const oa of range)
            for (const neutral of [0, 1]) {
              const { headline } = say(rf, ra, of_, oa, neutral);
              const why = `${headline} (Einsatz ${rf}/${ra}, Meinung ${of_}/${oa})`;
              // "mit echtem Einsatz" only when every real commitment points that way.
              if (headline === "Spricht dafür, mit echtem Einsatz.")
                expect(rf > 0 && ra === 0, why).toBe(true);
              if (headline === "Spricht dagegen, mit echtem Einsatz.")
                expect(ra > 0 && rf === 0, why).toBe(true);
              // "nur als Meinung" only when there is no Einsatz at all.
              if (headline.includes("nur als Meinung"))
                expect(rf + ra, why).toBe(0);
              // A direction in the headline is backed by evidence for it.
              if (headline.startsWith("Spricht dafür"))
                expect(rf + of_ > 0, why).toBe(true);
              if (headline.startsWith("Spricht")) {
                if (
                  headline.includes("dagegen") ||
                  headline.includes("eher dagegen")
                )
                  expect(ra + oa > 0, why).toBe(true);
              }
              if (headline === "Noch nichts belegt.")
                expect(rf + ra + of_ + oa + neutral, why).toBe(0);
            }
  });
});
