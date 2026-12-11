import { type Language, t } from "@zack/i18n";
import {
  type AiProblem,
  aiProblemText,
  detectAiProblem,
  problemText,
} from "./ai/problem.ts";

const voiceKeys = {
  transcription_failed: "serverErrors.voiceFailed",
  summary_failed: "serverErrors.voiceSummaryFailed",
} as const;

export type VoiceFailure = keyof typeof voiceKeys | AiProblem;

export function voiceFailureText(
  reason: VoiceFailure,
  language: Language,
): string {
  if (reason === "transcription_failed" || reason === "summary_failed")
    return t(language, voiceKeys[reason]);
  return aiProblemText(reason, language);
}

export function voiceFailureFor(source: {
  kind: string;
  status: string;
  error: string | null;
  meta: Record<string, unknown> | null;
}): VoiceFailure | null {
  if (source.kind !== "voice" || source.status !== "failed") return null;
  const reason = source.meta?.voiceFailure;
  if (
    typeof reason === "string" &&
    (Object.hasOwn(voiceKeys, reason) || Object.hasOwn(problemText, reason))
  )
    return reason as VoiceFailure;

  // Older failures stored only the localized diagnostic.
  for (const reason of ["transcription_failed", "summary_failed"] as const) {
    if (
      source.error === voiceFailureText(reason, "en") ||
      source.error === voiceFailureText(reason, "de")
    )
      return reason;
  }
  return detectAiProblem(source.error);
}
