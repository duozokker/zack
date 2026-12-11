import { expect, it } from "vitest";
import { keyGroups, keySentence, keyTiming, minutesText } from "./KeyReview";

const toni = { handle: "toni", name: "Toni" };
const jonas = { handle: "jonas", name: "Jonas" };
const item = (
  keys: string[],
  next: typeof toni | null,
  bundle = next ? "tonis-sammlung" : "team",
) => ({
  bundle,
  purpose: "Tests",
  personal: false,
  keys,
  owner: next ?? jonas,
  next,
});
const card = (items: ReturnType<typeof item>[]) => ({
  agent: { id: "a", handle: "funke", kind: "agent" as const },
  person: { id: "jonas", handle: "jonas", name: "Jonas" },
  reason: "Sprachsuche testen",
  minutes: 15,
  machine: null,
  task: null,
  items,
  vouched: null,
});

it("says per key and collection when its time starts in a mixed request", () => {
  // SPEECH_KEY is usable at this approval; TONI_KEY only after Toni's.
  const mixed = card([item(["SPEECH_KEY"], null), item(["TONI_KEY"], toni)]);
  expect(keyTiming(mixed, "de")).toBe(
    "Je 15 Minuten: SPEECH_KEY aus „team“ gilt ab deiner Freigabe, TONI_KEY aus „tonis-sammlung“ erst, wenn auch Toni freigibt.",
  );
  // Only the keys still ticked count.
  expect(keyTiming(mixed, "de", ["tonis-sammlung/TONI_KEY"])).toBe(
    "Gilt 15 Minuten, sobald auch Toni freigibt, denn es ist die Sammlung von Toni.",
  );
  expect(keyTiming(mixed, "de", ["team/SPEECH_KEY"])).toBe(
    "Gilt 15 Minuten ab deiner Freigabe.",
  );
  // A card from before collections offers bare names.
  expect(keyTiming(mixed, "de", ["SPEECH_KEY"])).toBe(
    "Gilt 15 Minuten ab deiner Freigabe.",
  );
  expect(
    keyTiming(card([item(["SPEECH_KEY", "SEARCH_KEY"], null)]), "de"),
  ).toBe("Gilt 15 Minuten ab deiner Freigabe.");
});

it("keeps the same name in two collections apart", () => {
  // Two projects, each with its own DATABASE_URL; only orchard is ticked.
  const two = card([
    item(["DATABASE_URL", "STRIPE_KEY"], null, "orchard"),
    item(["DATABASE_URL"], toni, "workshop"),
  ]);
  const offered = [
    "orchard/DATABASE_URL",
    "orchard/STRIPE_KEY",
    "workshop/DATABASE_URL",
  ];
  expect(keyTiming(two, "de", ["orchard/DATABASE_URL"])).toBe(
    "Gilt 15 Minuten ab deiner Freigabe.",
  );
  expect(keyTiming(two, "de", ["workshop/DATABASE_URL"])).toBe(
    "Gilt 15 Minuten, sobald auch Toni freigibt, denn es ist die Sammlung von Toni.",
  );
  expect(keyGroups(two, offered, "de")).toEqual([
    {
      heading: "Sammlung orchard",
      choices: [
        { value: "orchard/DATABASE_URL", label: "DATABASE_URL" },
        { value: "orchard/STRIPE_KEY", label: "STRIPE_KEY" },
      ],
    },
    {
      heading: "Sammlung workshop",
      choices: [{ value: "workshop/DATABASE_URL", label: "DATABASE_URL" }],
    },
  ]);
  expect(keySentence(two, "person", "jonas", "de")).toBe(
    "Dein Agent @funke möchte DATABASE_URL und STRIPE_KEY aus „orchard“ und DATABASE_URL aus „workshop“ 15 Minuten lang nutzen.",
  );
  expect(keySentence(two, "person", "jonas", "de", true)).toBe(
    "@funke möchte 3 Schlüssel nutzen.",
  );
});

it("says durations and timings with the plural each language needs", () => {
  expect(minutesText(1, "en")).toBe("1 minute");
  expect(minutesText(60, "de")).toBe("1 Stunde");
  expect(minutesText(120, "en")).toBe("2 hours");
  expect(minutesText(1440, "de")).toBe("1 Tag");
  expect(minutesText(2880, "en")).toBe("2 days");
  const mixed = card([item(["SPEECH_KEY"], null), item(["TONI_KEY"], toni)]);
  expect(keyTiming(mixed, "en")).toBe(
    "For 15 minutes each: SPEECH_KEY from “team” applies from your approval, TONI_KEY from “tonis-sammlung” once Toni also approves.",
  );
  expect(
    keyTiming(card([item(["SPEECH_KEY", "SEARCH_KEY"], null)]), "en"),
  ).toBe("Applies for 15 minutes from your approval.");
});
