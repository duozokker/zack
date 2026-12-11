export { resolvePlaybookForLanguage as localizePlaybook } from "@zack/core/playbooks";

import { type Language, languages, t } from "@zack/i18n";
import type { IdeaDetail } from "./model";

const templateNameKeys = [
  "serverPlaybooks.grundausstattung.name",
  "serverPlaybooks.marktWettbewerbscheck.name",
  "serverPlaybooks.bekannteFragen.name",
  "serverPlaybooks.landingpageTest.name",
  "serverPlaybooks.anzeigenPreistest.name",
  "serverPlaybooks.emailOutreach.name",
  "serverPlaybooks.coldCallingB2b.name",
  "serverPlaybooks.prototyp48h.name",
  "serverPlaybooks.vorverkaufPilot.name",
] as const;

const builtInKeys = [
  ...templateNameKeys,
  "webIdeas.nextDecide",
  "webIdeas.nextMarket",
  "webIdeas.nextPilotOrDecide",
  "webIdeas.nextRunning",
  "webIdeas.whyAds",
  "webIdeas.whyAsk",
  "webIdeas.whyDecide",
  "webIdeas.whyFirstMarket",
  "webIdeas.whyLanding",
  "webIdeas.whyMarket",
  "webIdeas.whyPilot",
  "webIdeas.whyPrototype",
  "webIdeas.whyRunning",
] as const;

// Workspaces can already have built-in rows stored with their original German copy.
const builtInText = new Map<string, (typeof builtInKeys)[number]>(
  builtInKeys.flatMap((key) =>
    languages.map((language) => [t(language, key), key] as const),
  ),
);

export function builtInIdeaText(value: string, language: Language) {
  const key = builtInText.get(value);
  return key ? t(language, key) : value;
}

export function localizeIdeaRecommendation(
  step: IdeaDetail["suggestedNextStep"],
  language: Language,
) {
  return {
    ...step,
    label: builtInIdeaText(step.label, language),
    reason: builtInIdeaText(step.reason, language),
  };
}
