import type { OpOutput } from "@zack/core";
import {
  formatDate,
  type Language,
  type PlainKey,
  translator,
} from "@zack/i18n";
import { ideaMoreViews, ideaTabs } from "../shell/views";

export type IdeaListItem = OpOutput<"idea.list">[number];
export type IdeaDetail = OpOutput<"idea.get">;
export type ExperimentItem = OpOutput<"experiment.list">[number];
export type PlaybookItem = OpOutput<"playbook.list">[number];

export type IdeaStage = IdeaListItem["stage"];
export type IdeaDecision = "bauen" | "geparkt" | "verworfen";
export type DecisionReason = NonNullable<IdeaListItem["decisionReason"]>;
export type AssumptionKind = IdeaDetail["assumptions"][number]["kind"];
export type AssumptionLevel = IdeaDetail["assumptions"][number]["importance"];
export type AssumptionState = IdeaDetail["assumptions"][number]["state"];
export type EvidenceKind = IdeaDetail["evidence"][number]["kind"];
export type EvidenceVerdict = IdeaDetail["evidence"][number]["verdict"];
export type EvidenceStrength = IdeaDetail["evidence"][number]["strength"];
export type ExperimentOutcome = NonNullable<
  IdeaDetail["experiments"][number]["outcome"]
>;

/** Every idea view: the tabs and the ones behind the menu (`shell/views.ts`). */
export const ideaViews = [...ideaTabs, ...ideaMoreViews] as const;
export type IdeaView = (typeof ideaViews)[number];

export const ideaViewLabel: Record<IdeaView, PlainKey> = {
  wand: "webIdeas.wall",
  pipeline: "webIdeas.pipeline",
  matrix: "webIdeas.matrix",
  experimente: "webIdeas.experimente",
  archiv: "webIdeas.archive",
  vorlagen: "webIdeas.templates",
};

export const stageLabel: Record<IdeaStage, PlainKey> = {
  funke: "webIdeas.spark",
  auswahl: "webIdeas.shortlist",
  validierung: "webIdeas.validation",
  bauen: "webIdeas.build",
  geparkt: "webIdeas.parked",
  verworfen: "webIdeas.discarded",
};

export const decisionReasonLabel: Record<DecisionReason, PlainKey> = {
  kein_akutes_problem: "webIdeas.keinAkutesProblem",
  zahlt_keiner: "webIdeas.zahltKeiner",
  vertrieb_zu_schwer: "webIdeas.vertriebZuSchwer",
  technisch_nicht_machbar: "webIdeas.technischNichtMachbar",
  rechtliche_huerde: "webIdeas.rechtlicheHuerde",
  platzhirsch_zu_stark: "webIdeas.platzhirschZuStark",
  passt_nicht_zu_uns: "webIdeas.passtNichtZuUns",
  anderes: "webIdeas.otherReason",
};

export const decisionReasons = Object.keys(
  decisionReasonLabel,
) as DecisionReason[];

export const assumptionKindLabel: Record<AssumptionKind, PlainKey> = {
  wollen: "webIdeas.wollenSieEs",
  zahlen: "webIdeas.zahltEsSichAus",
  bauen: "webIdeas.koennenWirEsBauen",
};

export const assumptionStateLabel: Record<AssumptionState, PlainKey> = {
  offen: "labels.statusTodo",
  wird_geprueft: "webIdeas.wirdGeprueft",
  bestaetigt: "webIdeas.confirmed",
  widerlegt: "webIdeas.refuted",
};

export const evidenceKindLabel: Record<EvidenceKind, PlainKey> = {
  gespraech: "webIdeas.conversation",
  zahl: "webIdeas.number",
  zusage: "webIdeas.zusageLoiAnzahlung",
  wettbewerber: "webIdeas.competitor",
  demo: "webIdeas.demo",
  sonstiges: "webIdeas.otherEvidence",
};

export const evidenceVerdictLabel: Record<EvidenceVerdict, PlainKey> = {
  stuetzt: "webIdeas.stuetzt",
  widerspricht: "webIdeas.widerspricht",
  neutral: "webIdeas.neutral",
};

export const evidenceStrengthLabel: Record<EvidenceStrength, PlainKey> = {
  einsatz: "webIdeas.commitment",
  meinung: "webIdeas.meinung2",
};

export const outcomeLabel: Record<ExperimentOutcome, PlainKey> = {
  bestanden: "webIdeas.passed",
  durchgefallen: "webIdeas.failed",
  unklar: "webIdeas.inconclusive",
};

export const playbookAssigneeLabel: Record<
  "owner" | "agent" | "nobody",
  PlainKey
> = {
  owner: "webIdeas.verantwortlich",
  agent: "labels.weightEasyHint",
  nobody: "labels.statusTodo",
};

export function ideasForView(
  view: IdeaView,
  activeIdeas: IdeaListItem[],
  allIdeas: IdeaListItem[],
): IdeaListItem[] {
  return view === "archiv" ? allIdeas : activeIdeas;
}

export const ideaId = (num: number) => `I-${num}`;

export function formatShortDate(
  iso: string | null | undefined,
  language: Language,
) {
  if (!iso) return "";
  const date = new Date(iso.length === 10 ? `${iso}T12:00:00` : iso);
  if (Number.isNaN(date.getTime())) return iso;
  return formatDate(language, date, {
    day: "numeric",
    month: "short",
    year:
      date.getFullYear() === new Date().getFullYear() ? undefined : "numeric",
  });
}

/** Find existing ideas whose words overlap with what the user is typing. */
export function findSimilarIdeas(
  draftTitle: string,
  ideas: IdeaListItem[],
): IdeaListItem[] {
  const words = draftTitle
    .toLowerCase()
    .split(/[^a-z0-9äöüß]+/i)
    .filter((w) => w.length >= 3);
  if (words.length === 0) return [];
  const scored: { idea: IdeaListItem; score: number }[] = [];
  for (const item of ideas) {
    const hay =
      `${item.title} ${item.summary ?? ""} ${item.tags.join(" ")}`.toLowerCase();
    let hits = 0;
    for (const w of words) {
      if (hay.includes(w)) hits++;
    }
    if (
      hits > 0 &&
      (hits >= 2 || (words.length === 1 && hits === 1 && words[0].length >= 4))
    ) {
      scored.push({ idea: item, score: hits / words.length });
    }
  }
  return scored
    .sort((a, b) => b.score - a.score || b.idea.votes - a.idea.votes)
    .slice(0, 4)
    .map((s) => s.idea);
}

/**
 * What the evidence says, in words: one headline and the counts behind it.
 * Only "Einsatz" (money, calendar time, an introduction, real data) counts
 * as proof, so the headline names a direction as proven only when Einsatz
 * points that way. Opinions are named as opinions, and when Einsatz and
 * opinions disagree the headline says so instead of picking one.
 */
export function verdict(
  summary: {
    einsatz: number;
    meinung: number;
    supports: number;
    contradicts: number;
    einsatzSupports: number;
    einsatzContradicts: number;
  },
  language: Language,
) {
  const t = translator(language);
  const { einsatz, meinung, supports, contradicts } = summary;
  const { einsatzSupports: realFor, einsatzContradicts: realAgainst } = summary;
  if (!supports && !contradicts && !einsatz && !meinung)
    return {
      headline: t("webIdeas.nochNichtsBelegt"),
      detail: t("webIdeas.einErsterTestKlaert"),
    };
  const opinionFor = supports - realFor;
  const opinionAgainst = contradicts - realAgainst;
  const detail = t("webIdeas.einsatzDafuerDagegenMeinung", {
    realFor,
    realAgainst,
    opinionFor,
    opinionAgainst,
  });
  // Direction of the real commitments and of the opinions: 1, 0 or -1.
  const real = Math.sign(realFor - realAgainst);
  const opinion = Math.sign(opinionFor - opinionAgainst);
  const headline = (() => {
    // Real commitments on both sides: say so, whatever the opinions think.
    if (real > 0 && realAgainst > 0)
      return t("webIdeas.echterEinsatzSprichtUeberwiegend");
    if (real < 0 && realFor > 0)
      return t("webIdeas.echterEinsatzSprichtUeberwiegend2");
    if (real > 0)
      return opinion < 0
        ? t("webIdeas.echterEinsatzSprichtDafuer")
        : t("webIdeas.sprichtDafuerMitEchtem");
    if (real < 0)
      return opinion > 0
        ? t("webIdeas.echterEinsatzSprichtDagegen")
        : t("webIdeas.sprichtDagegenMitEchtem");
    if (realFor > 0) return t("webIdeas.echterEinsatzHaeltSich");
    if (opinion > 0) return t("webIdeas.sprichtDafuerBisherNur");
    if (opinion < 0) return t("webIdeas.sprichtEherDagegenBisher");
    return opinionFor > 0
      ? t("webIdeas.nochUnentschieden")
      : t("webIdeas.nochKeinKlaresUrteil");
  })();
  return { headline, detail };
}
