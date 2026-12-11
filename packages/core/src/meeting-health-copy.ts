import { type Language, t } from "@zack/i18n";

export type MeetingHealth = { provider: "google" | "slack" } & (
  | { kind: "empty"; count: number }
  | { kind: "none_since_connect"; days: number }
  | { kind: "quiet"; days: number; usualDays: number | null }
);

export function meetingHealthText(
  health: MeetingHealth,
  language: Language,
): string {
  const path = t(
    language,
    health.provider === "google"
      ? "serverErrors.meetingAutoNotesGoogle"
      : "serverErrors.meetingAutoNotesSlack",
  );
  switch (health.kind) {
    case "empty":
      return t(language, "serverErrors.meetingHealthEmpty", {
        count: health.count,
        path,
      });
    case "none_since_connect":
      return t(language, "serverErrors.meetingHealthNoneSinceConnect", {
        days: health.days,
        path,
      });
    case "quiet":
      return t(language, "serverErrors.meetingHealthQuiet", {
        days: health.days,
        rhythm:
          health.usualDays === null
            ? t(language, "serverErrors.meetingHealthDaily")
            : t(language, "serverErrors.meetingHealthEveryDays", {
                days: health.usualDays,
              }),
        path,
      });
  }
}
