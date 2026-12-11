import { type Language, languages, t } from "@zack/i18n";

const reasons = [
  ["webMeetings.aiBudget", "serverErrors.aiBudget"],
  ["webMeetings.aiNoKey", "serverErrors.aiNoKey"],
  ["webMeetings.aiInvalidKey", "serverErrors.aiInvalidKey"],
  ["webMeetings.aiNoCredit", "serverErrors.aiNoCredit"],
  ["webMeetings.aiOutage", "serverErrors.aiOutage"],
  ["webMeetings.aiNoModel", "serverErrors.aiNoModel"],
  ["webMeetings.aiRefused", "serverErrors.aiRefused"],
  ["webMeetings.aiInvalidOutput", "serverErrors.aiInvalidOutput"],
  ["webMeetings.aiFailed", "serverErrors.aiFailed"],
  [
    "webMeetings.slackNotConfigured",
    "serverErrors.meetingSlackNotConfiguredShort",
  ],
  ["webMeetings.googleDelegation", "serverErrors.googleDelegation"],
  ["webMeetings.googleKey", "serverErrors.googleInvalidGrant"],
  ["webMeetings.googleForbidden", "serverErrors.googleForbidden"],
  ["webMeetings.googleRateLimit", "serverErrors.googleRateLimited"],
  ["webMeetings.googleUnavailable", "serverErrors.googleUnreachable"],
  ["webMeetings.analysisFailed", "webMeetings.analysisFailed"],
] as const;

/** Localizes server protocol / stored meeting reasons into the viewer's language. */
export function meetingReason(
  reason: unknown,
  language: Language,
  fallback:
    | "webMeetings.dieKiIstGerade"
    | "webMeetings.connectionProblem" = "webMeetings.dieKiIstGerade",
) {
  if (typeof reason !== "string") return t(language, fallback);
  const match = reasons.find((aliases) =>
    aliases.some((key) => languages.some((lang) => t(lang, key) === reason)),
  );
  if (match) return t(language, match[0]);
  const googleStatus =
    /^(?:Google antwortet mit Fehler|Google responded with error) (\d+)\./.exec(
      reason,
    )?.[1];
  if (googleStatus)
    return t(language, "webMeetings.googleError", { status: googleStatus });
  if (language === "de") return reason;
  return t(language, fallback);
}
