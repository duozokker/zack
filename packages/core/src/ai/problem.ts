import { type Language, t } from "@zack/i18n";

/**
 * Why a job ran without a model. `persistent` problems (no key, invalid key,
 * no credit, budget spent) will not go away by retrying soon: callers degrade
 * to what they do without a model.
 */
export type AiProblem =
  | "no_key"
  | "invalid_key"
  | "no_credit"
  | "budget"
  | "outage"
  | "no_model"
  | "refused"
  | "invalid_output"
  | "failed";
export class AiUnavailable extends Error {
  constructor(
    readonly problem: AiProblem,
    message: string,
  ) {
    super(message);
  }
  get persistent() {
    return [
      "no_key",
      "invalid_key",
      "no_credit",
      "budget",
      "no_model",
    ].includes(this.problem);
  }
}

const problemKey = {
  budget: "serverErrors.aiBudget",
  no_key: "serverErrors.aiNoKey",
  invalid_key: "serverErrors.aiInvalidKey",
  no_credit: "serverErrors.aiNoCredit",
  outage: "serverErrors.aiOutage",
  no_model: "serverErrors.aiNoModel",
  refused: "serverErrors.aiRefused",
  invalid_output: "serverErrors.aiInvalidOutput",
  failed: "serverErrors.aiFailed",
} as const satisfies Record<AiProblem, string>;

export function aiProblemText(problem: AiProblem, language: Language): string {
  return t(language, problemKey[problem]);
}

/** Identifies a known AI problem code from a stored German or English message. */
export function detectAiProblem(
  message: string | null | undefined,
): AiProblem | null {
  if (!message) return null;
  for (const problem of Object.keys(problemKey) as AiProblem[]) {
    if (
      message === aiProblemText(problem, "de") ||
      message === aiProblemText(problem, "en")
    )
      return problem;
  }
  return null;
}

/** Localizes a persisted AI problem string into the reader's language. */
export function translateAiProblem(
  message: string | null | undefined,
  language: Language,
): string | null {
  if (!message) return null;
  const code = detectAiProblem(message);
  return code ? aiProblemText(code, language) : message;
}

/** Shown on shared surfaces (sources, tasks, Slack): no amounts. */
export const problemText: Record<AiProblem, string> = {
  budget: aiProblemText("budget", "de"),
  no_key: aiProblemText("no_key", "de"),
  invalid_key: aiProblemText("invalid_key", "de"),
  no_credit: aiProblemText("no_credit", "de"),
  outage: aiProblemText("outage", "de"),
  no_model: aiProblemText("no_model", "de"),
  refused: aiProblemText("refused", "de"),
  invalid_output: aiProblemText("invalid_output", "de"),
  failed: aiProblemText("failed", "de"),
};
