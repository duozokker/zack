import { type Language, type PlainKey, t } from "@zack/i18n";
import type { PlaybookStep } from "../db/schema.ts";

export type BuiltInPlaybook = {
  slug: string;
  name: string;
  whenToUse: string;
  hypothesisTemplate: string;
  metric: string;
  defaultThreshold: string;
  typicalDurationDays: number;
  durationLabel: string;
  steps: PlaybookStep[];
  notice: string | null;
};

type BuiltInStepDef = {
  titleKey: PlainKey;
  bodyKey: PlainKey;
  weight: PlaybookStep["weight"];
  defaultAssignee: PlaybookStep["defaultAssignee"];
  dayOffset: number;
};

type BuiltInPlaybookDef = {
  slug: string;
  nameKey: PlainKey;
  whenToUseKey: PlainKey;
  hypothesisTemplateKey: PlainKey;
  metricKey: PlainKey;
  defaultThresholdKey: PlainKey;
  typicalDurationDays: number;
  durationLabelKey: PlainKey;
  noticeKey: PlainKey | null;
  steps: readonly BuiltInStepDef[];
};

const builtInPlaybookDefs: readonly BuiltInPlaybookDef[] = [
  {
    slug: "grundausstattung",
    nameKey: "serverPlaybooks.grundausstattung.name",
    whenToUseKey: "serverPlaybooks.grundausstattung.whenToUse",
    hypothesisTemplateKey:
      "serverPlaybooks.grundausstattung.hypothesisTemplate",
    metricKey: "serverPlaybooks.grundausstattung.metric",
    defaultThresholdKey: "serverPlaybooks.grundausstattung.defaultThreshold",
    typicalDurationDays: 3,
    durationLabelKey: "serverPlaybooks.grundausstattung.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.grundausstattung.step1.title",
        bodyKey: "serverPlaybooks.grundausstattung.step1.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.grundausstattung.step2.title",
        bodyKey: "serverPlaybooks.grundausstattung.step2.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 1,
      },
      {
        titleKey: "serverPlaybooks.grundausstattung.step3.title",
        bodyKey: "serverPlaybooks.grundausstattung.step3.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 1,
      },
      {
        titleKey: "serverPlaybooks.grundausstattung.step4.title",
        bodyKey: "serverPlaybooks.grundausstattung.step4.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 1,
      },
      {
        titleKey: "serverPlaybooks.grundausstattung.step5.title",
        bodyKey: "serverPlaybooks.grundausstattung.step5.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 2,
      },
      {
        titleKey: "serverPlaybooks.grundausstattung.step6.title",
        bodyKey: "serverPlaybooks.grundausstattung.step6.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 2,
      },
      {
        titleKey: "serverPlaybooks.grundausstattung.step7.title",
        bodyKey: "serverPlaybooks.grundausstattung.step7.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 2,
      },
    ],
  },
  {
    slug: "markt-wettbewerbscheck",
    nameKey: "serverPlaybooks.marktWettbewerbscheck.name",
    whenToUseKey: "serverPlaybooks.marktWettbewerbscheck.whenToUse",
    hypothesisTemplateKey:
      "serverPlaybooks.marktWettbewerbscheck.hypothesisTemplate",
    metricKey: "serverPlaybooks.marktWettbewerbscheck.metric",
    defaultThresholdKey:
      "serverPlaybooks.marktWettbewerbscheck.defaultThreshold",
    typicalDurationDays: 1,
    durationLabelKey: "serverPlaybooks.marktWettbewerbscheck.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.marktWettbewerbscheck.step1.title",
        bodyKey: "serverPlaybooks.marktWettbewerbscheck.step1.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.marktWettbewerbscheck.step2.title",
        bodyKey: "serverPlaybooks.marktWettbewerbscheck.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.marktWettbewerbscheck.step3.title",
        bodyKey: "serverPlaybooks.marktWettbewerbscheck.step3.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.marktWettbewerbscheck.step4.title",
        bodyKey: "serverPlaybooks.marktWettbewerbscheck.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 1,
      },
    ],
  },
  {
    slug: "bekannte-fragen",
    nameKey: "serverPlaybooks.bekannteFragen.name",
    whenToUseKey: "serverPlaybooks.bekannteFragen.whenToUse",
    hypothesisTemplateKey: "serverPlaybooks.bekannteFragen.hypothesisTemplate",
    metricKey: "serverPlaybooks.bekannteFragen.metric",
    defaultThresholdKey: "serverPlaybooks.bekannteFragen.defaultThreshold",
    typicalDurationDays: 7,
    durationLabelKey: "serverPlaybooks.bekannteFragen.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.bekannteFragen.step1.title",
        bodyKey: "serverPlaybooks.bekannteFragen.step1.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.bekannteFragen.step2.title",
        bodyKey: "serverPlaybooks.bekannteFragen.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.bekannteFragen.step3.title",
        bodyKey: "serverPlaybooks.bekannteFragen.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 5,
      },
      {
        titleKey: "serverPlaybooks.bekannteFragen.step4.title",
        bodyKey: "serverPlaybooks.bekannteFragen.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 7,
      },
    ],
  },
  {
    slug: "landingpage-test",
    nameKey: "serverPlaybooks.landingpageTest.name",
    whenToUseKey: "serverPlaybooks.landingpageTest.whenToUse",
    hypothesisTemplateKey: "serverPlaybooks.landingpageTest.hypothesisTemplate",
    metricKey: "serverPlaybooks.landingpageTest.metric",
    defaultThresholdKey: "serverPlaybooks.landingpageTest.defaultThreshold",
    typicalDurationDays: 10,
    durationLabelKey: "serverPlaybooks.landingpageTest.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.landingpageTest.step1.title",
        bodyKey: "serverPlaybooks.landingpageTest.step1.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.landingpageTest.step2.title",
        bodyKey: "serverPlaybooks.landingpageTest.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 2,
      },
      {
        titleKey: "serverPlaybooks.landingpageTest.step3.title",
        bodyKey: "serverPlaybooks.landingpageTest.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 7,
      },
      {
        titleKey: "serverPlaybooks.landingpageTest.step4.title",
        bodyKey: "serverPlaybooks.landingpageTest.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 9,
      },
      {
        titleKey: "serverPlaybooks.landingpageTest.step5.title",
        bodyKey: "serverPlaybooks.landingpageTest.step5.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 10,
      },
    ],
  },
  {
    slug: "anzeigen-preistest",
    nameKey: "serverPlaybooks.anzeigenPreistest.name",
    whenToUseKey: "serverPlaybooks.anzeigenPreistest.whenToUse",
    hypothesisTemplateKey:
      "serverPlaybooks.anzeigenPreistest.hypothesisTemplate",
    metricKey: "serverPlaybooks.anzeigenPreistest.metric",
    defaultThresholdKey: "serverPlaybooks.anzeigenPreistest.defaultThreshold",
    typicalDurationDays: 10,
    durationLabelKey: "serverPlaybooks.anzeigenPreistest.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.anzeigenPreistest.step1.title",
        bodyKey: "serverPlaybooks.anzeigenPreistest.step1.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.anzeigenPreistest.step2.title",
        bodyKey: "serverPlaybooks.anzeigenPreistest.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 2,
      },
      {
        titleKey: "serverPlaybooks.anzeigenPreistest.step3.title",
        bodyKey: "serverPlaybooks.anzeigenPreistest.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 3,
      },
      {
        titleKey: "serverPlaybooks.anzeigenPreistest.step4.title",
        bodyKey: "serverPlaybooks.anzeigenPreistest.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 10,
      },
    ],
  },
  {
    slug: "email-outreach",
    nameKey: "serverPlaybooks.emailOutreach.name",
    whenToUseKey: "serverPlaybooks.emailOutreach.whenToUse",
    hypothesisTemplateKey: "serverPlaybooks.emailOutreach.hypothesisTemplate",
    metricKey: "serverPlaybooks.emailOutreach.metric",
    defaultThresholdKey: "serverPlaybooks.emailOutreach.defaultThreshold",
    typicalDurationDays: 12,
    durationLabelKey: "serverPlaybooks.emailOutreach.durationLabel",
    noticeKey: "serverPlaybooks.emailOutreach.notice",
    steps: [
      {
        titleKey: "serverPlaybooks.emailOutreach.step1.title",
        bodyKey: "serverPlaybooks.emailOutreach.step1.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.emailOutreach.step2.title",
        bodyKey: "serverPlaybooks.emailOutreach.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 1,
      },
      {
        titleKey: "serverPlaybooks.emailOutreach.step3.title",
        bodyKey: "serverPlaybooks.emailOutreach.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 2,
      },
      {
        titleKey: "serverPlaybooks.emailOutreach.step4.title",
        bodyKey: "serverPlaybooks.emailOutreach.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 8,
      },
      {
        titleKey: "serverPlaybooks.emailOutreach.step5.title",
        bodyKey: "serverPlaybooks.emailOutreach.step5.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 12,
      },
    ],
  },
  {
    slug: "cold-calling-b2b",
    nameKey: "serverPlaybooks.coldCallingB2b.name",
    whenToUseKey: "serverPlaybooks.coldCallingB2b.whenToUse",
    hypothesisTemplateKey: "serverPlaybooks.coldCallingB2b.hypothesisTemplate",
    metricKey: "serverPlaybooks.coldCallingB2b.metric",
    defaultThresholdKey: "serverPlaybooks.coldCallingB2b.defaultThreshold",
    typicalDurationDays: 4,
    durationLabelKey: "serverPlaybooks.coldCallingB2b.durationLabel",
    noticeKey: "serverPlaybooks.coldCallingB2b.notice",
    steps: [
      {
        titleKey: "serverPlaybooks.coldCallingB2b.step1.title",
        bodyKey: "serverPlaybooks.coldCallingB2b.step1.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.coldCallingB2b.step2.title",
        bodyKey: "serverPlaybooks.coldCallingB2b.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.coldCallingB2b.step3.title",
        bodyKey: "serverPlaybooks.coldCallingB2b.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 3,
      },
      {
        titleKey: "serverPlaybooks.coldCallingB2b.step4.title",
        bodyKey: "serverPlaybooks.coldCallingB2b.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 4,
      },
    ],
  },
  {
    slug: "prototyp-48h",
    nameKey: "serverPlaybooks.prototyp48h.name",
    whenToUseKey: "serverPlaybooks.prototyp48h.whenToUse",
    hypothesisTemplateKey: "serverPlaybooks.prototyp48h.hypothesisTemplate",
    metricKey: "serverPlaybooks.prototyp48h.metric",
    defaultThresholdKey: "serverPlaybooks.prototyp48h.defaultThreshold",
    typicalDurationDays: 5,
    durationLabelKey: "serverPlaybooks.prototyp48h.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.prototyp48h.step1.title",
        bodyKey: "serverPlaybooks.prototyp48h.step1.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.prototyp48h.step2.title",
        bodyKey: "serverPlaybooks.prototyp48h.step2.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 2,
      },
      {
        titleKey: "serverPlaybooks.prototyp48h.step3.title",
        bodyKey: "serverPlaybooks.prototyp48h.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 4,
      },
      {
        titleKey: "serverPlaybooks.prototyp48h.step4.title",
        bodyKey: "serverPlaybooks.prototyp48h.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 5,
      },
    ],
  },
  {
    slug: "vorverkauf-pilot",
    nameKey: "serverPlaybooks.vorverkaufPilot.name",
    whenToUseKey: "serverPlaybooks.vorverkaufPilot.whenToUse",
    hypothesisTemplateKey: "serverPlaybooks.vorverkaufPilot.hypothesisTemplate",
    metricKey: "serverPlaybooks.vorverkaufPilot.metric",
    defaultThresholdKey: "serverPlaybooks.vorverkaufPilot.defaultThreshold",
    typicalDurationDays: 21,
    durationLabelKey: "serverPlaybooks.vorverkaufPilot.durationLabel",
    noticeKey: null,
    steps: [
      {
        titleKey: "serverPlaybooks.vorverkaufPilot.step1.title",
        bodyKey: "serverPlaybooks.vorverkaufPilot.step1.body",
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
      {
        titleKey: "serverPlaybooks.vorverkaufPilot.step2.title",
        bodyKey: "serverPlaybooks.vorverkaufPilot.step2.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 5,
      },
      {
        titleKey: "serverPlaybooks.vorverkaufPilot.step3.title",
        bodyKey: "serverPlaybooks.vorverkaufPilot.step3.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 12,
      },
      {
        titleKey: "serverPlaybooks.vorverkaufPilot.step4.title",
        bodyKey: "serverPlaybooks.vorverkaufPilot.step4.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 19,
      },
      {
        titleKey: "serverPlaybooks.vorverkaufPilot.step5.title",
        bodyKey: "serverPlaybooks.vorverkaufPilot.step5.body",
        weight: "hard",
        defaultAssignee: "owner",
        dayOffset: 21,
      },
    ],
  },
];

const builtInPlaybookDefBySlug = new Map(
  builtInPlaybookDefs.map((def) => [def.slug, def]),
);

function renderBuiltInPlaybook(
  def: BuiltInPlaybookDef,
  language: Language,
): BuiltInPlaybook {
  return {
    slug: def.slug,
    name: t(language, def.nameKey),
    whenToUse: t(language, def.whenToUseKey),
    hypothesisTemplate: t(language, def.hypothesisTemplateKey),
    metric: t(language, def.metricKey),
    defaultThreshold: t(language, def.defaultThresholdKey),
    typicalDurationDays: def.typicalDurationDays,
    durationLabel: t(language, def.durationLabelKey),
    notice: def.noticeKey ? t(language, def.noticeKey) : null,
    steps: def.steps.map((step) => ({
      title: t(language, step.titleKey),
      body: t(language, step.bodyKey),
      weight: step.weight,
      defaultAssignee: step.defaultAssignee,
      dayOffset: step.dayOffset,
    })),
  };
}

/** One built-in playbook rendered from the shared catalogue in `language`. */
export function builtInPlaybookIn(
  slug: string,
  language: Language,
): BuiltInPlaybook | null {
  const def = builtInPlaybookDefBySlug.get(slug);
  return def ? renderBuiltInPlaybook(def, language) : null;
}

/** All nine built-in validation playbooks rendered in `language`. */
export function builtInPlaybooksIn(language: Language): BuiltInPlaybook[] {
  return builtInPlaybookDefs.map((def) => renderBuiltInPlaybook(def, language));
}

/**
 * Resolves untouched built-in playbook fields and steps into `language` while
 * preserving any custom text a person edited onto the playbook row.
 */
export function resolvePlaybookForLanguage<
  T extends Pick<
    BuiltInPlaybook,
    | "slug"
    | "name"
    | "whenToUse"
    | "hypothesisTemplate"
    | "metric"
    | "defaultThreshold"
    | "durationLabel"
    | "steps"
    | "notice"
  > & { builtIn?: boolean },
>(pb: T, language: Language): T {
  if (!pb.builtIn) return pb;
  const de = builtInPlaybookIn(pb.slug, "de");
  const en = builtInPlaybookIn(pb.slug, "en");
  if (!de || !en) return pb;
  const target = language === "de" ? de : en;

  const pick = <V extends string | null | undefined>(
    current: V,
    deVal: V,
    enVal: V,
    targetVal: V,
  ): V => (current === deVal || current === enVal ? targetVal : current);

  return {
    ...pb,
    name: pick(pb.name, de.name, en.name, target.name),
    whenToUse: pick(pb.whenToUse, de.whenToUse, en.whenToUse, target.whenToUse),
    hypothesisTemplate: pick(
      pb.hypothesisTemplate,
      de.hypothesisTemplate,
      en.hypothesisTemplate,
      target.hypothesisTemplate,
    ),
    metric: pick(pb.metric, de.metric, en.metric, target.metric),
    defaultThreshold: pick(
      pb.defaultThreshold,
      de.defaultThreshold,
      en.defaultThreshold,
      target.defaultThreshold,
    ),
    durationLabel: pick(
      pb.durationLabel,
      de.durationLabel,
      en.durationLabel,
      target.durationLabel,
    ),
    notice: pick(pb.notice, de.notice, en.notice, target.notice),
    steps: pb.steps.map((step) => {
      const match = (field: "title" | "body") => {
        const value = step[field];
        const index = de.steps.findIndex(
          (original, i) =>
            original[field] === value || en.steps[i][field] === value,
        );
        return index === -1 ? value : target.steps[index][field];
      };
      return {
        ...step,
        title: match("title") ?? step.title,
        ...(step.body == null ? {} : { body: match("body") }),
      };
    }),
  };
}

/** Supplies the workspace default only when the caller omits the field. */
export function resolveBuiltInExperimentField(
  pb: {
    slug: string;
    builtIn: boolean;
    name: string;
    hypothesisTemplate: string;
    metric: string;
    defaultThreshold: string;
  },
  field: "name" | "hypothesisTemplate" | "metric" | "defaultThreshold",
  submitted: string | undefined,
  language: Language,
): string {
  if (submitted !== undefined) return submitted;
  return resolvePlaybookForLanguage(
    {
      ...pb,
      whenToUse: "",
      durationLabel: "",
      notice: null,
      steps: [],
    },
    language,
  )[field];
}

/**
 * The nine built-in validation playbooks shipped with Zack (canonical German
 * seed rows for database installation).
 */
export const builtInPlaybooks: readonly BuiltInPlaybook[] =
  builtInPlaybooksIn("de");
