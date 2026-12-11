import { expect, it } from "vitest";
import { type Bundle, filterBundles, liveBundles, nextGrantEnd } from "./model";

const grant = (until: string | null) =>
  ({
    id: until ?? "open",
    names: ["SPEECH_KEY"],
    until,
  }) as Bundle["grants"][number];
const bundle = (grants: Bundle["grants"]) =>
  ({ name: "team", grants }) as Bundle;

it("drops a grant as soon as its end has passed, before the server says so", () => {
  const now = new Date("2026-12-08T20:40:00Z");
  const [team] = liveBundles(
    [
      bundle([
        grant("2026-12-08T20:39:00Z"),
        grant("2026-12-08T20:41:00Z"),
        grant(null),
      ]),
    ],
    now,
  );
  expect(team.grants.map((g) => g.until)).toEqual([
    "2026-12-08T20:41:00Z",
    null,
  ]);
  // The page re-renders exactly when the next grant ends.
  expect(nextGrantEnd([team], now)).toBe(60_000);
  expect(nextGrantEnd([bundle([grant(null)])], now)).toBeNull();
});

it("filters collections by name, purpose, key name and service alias", () => {
  const mk = (
    name: string,
    purpose: string,
    keys: { name: string; services?: string[] }[],
    personal = false,
  ) =>
    ({
      name,
      personal,
      purpose,
      keys: keys.map((k) => ({
        name: k.name,
        services: k.services ?? [],
        version: 1,
        changedAt: null,
      })),
      grants: [],
    }) as unknown as Bundle;
  const all = [
    mk("orchard-dev", "Orchard lokal starten", [
      { name: "DATABASE_URL", services: ["db"] },
      { name: "STRIPE_SECRET_KEY" },
    ]),
    mk("workshop-prod", "Workshop Produktion", [
      { name: "DATABASE_URL" },
      { name: "SPEECH_KEY", services: ["sprache"] },
    ]),
    mk("personal-1", "Eigene", [{ name: "KARTEN_API_KEY" }], true),
  ];
  // Empty query returns everything
  expect(filterBundles(all, "  ").map((r) => r.bundle.name)).toEqual([
    "orchard-dev",
    "workshop-prod",
    "personal-1",
  ]);
  // Collection name keeps all keys of the matching collection
  const byName = filterBundles(all, "orchard");
  expect(byName.map((r) => [r.bundle.name, r.keys.map((k) => k.name)])).toEqual(
    [["orchard-dev", ["DATABASE_URL", "STRIPE_SECRET_KEY"]]],
  );
  // Purpose keeps all keys of the matching collection
  const byPurpose = filterBundles(all, "produktion");
  expect(byPurpose.map((r) => r.bundle.name)).toEqual(["workshop-prod"]);
  // Key name narrows to only the matching key
  const byKey = filterBundles(all, "stripe");
  expect(byKey.map((r) => [r.bundle.name, r.keys.map((k) => k.name)])).toEqual([
    ["orchard-dev", ["STRIPE_SECRET_KEY"]],
  ]);
  // Service alias narrows to only the matching key
  const byAlias = filterBundles(all, "sprache");
  expect(
    byAlias.map((r) => [r.bundle.name, r.keys.map((k) => k.name)]),
  ).toEqual([["workshop-prod", ["SPEECH_KEY"]]]);
  // Multi-term query narrows across collection and key
  const byMulti = filterBundles(all, "orchard db");
  expect(
    byMulti.map((r) => [r.bundle.name, r.keys.map((k) => k.name)]),
  ).toEqual([["orchard-dev", ["DATABASE_URL"]]]);
  // Personal matches both "personal" and its German label
  expect(filterBundles(all, "Nur für dich").map((r) => r.bundle.name)).toEqual([
    "personal-1",
  ]);
  expect(filterBundles(all, "personal").map((r) => r.bundle.name)).toEqual([
    "personal-1",
  ]);
  // No match returns empty
  expect(filterBundles(all, "nicht-vorhanden")).toEqual([]);
});
