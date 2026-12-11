import { createSign } from "node:crypto";
import { type Language, t } from "@zack/i18n";
import { z } from "zod";

/**
 * Google Workspace access with a service account and domain-wide delegation:
 * an admin authorises the client ID once, then Zack reads every member's
 * meetings without per-person consent. Only documented REST endpoints:
 * Admin SDK Directory, Meet REST API v2, Drive v3 export, Calendar v3.
 */
export const googleScopes = [
  "https://www.googleapis.com/auth/admin.directory.user.readonly",
  "https://www.googleapis.com/auth/meetings.space.readonly",
  "https://www.googleapis.com/auth/meetings.space.settings",
  "https://www.googleapis.com/auth/drive.meet.readonly",
  "https://www.googleapis.com/auth/calendar.events.readonly",
] as const;

export const serviceAccountKey = z.object({
  type: z.literal("service_account"),
  client_email: z.email(),
  client_id: z.string().min(1),
  private_key: z.string().includes("PRIVATE KEY"),
  token_uri: z.url().optional(),
});
export type ServiceAccountKey = z.infer<typeof serviceAccountKey>;

export type GoogleUser = { id: string; email: string; name: string };
export type ConferenceRecord = {
  name: string;
  startTime: string;
  endTime?: string;
  space: string;
};
export type GoogleParticipant = {
  name: string;
  signedinUser?: { user: string; displayName?: string };
  anonymousUser?: { displayName?: string };
  phoneUser?: { displayName?: string };
};
type Artifact = {
  name: string;
  state?: "STATE_UNSPECIFIED" | "STARTED" | "ENDED" | "FILE_GENERATED";
  docsDestination?: { document?: string; exportUri?: string };
};
export type TranscriptEntry = {
  participant?: string;
  text?: string;
  startTime?: string;
};
export type CalendarEvent = {
  id: string;
  status?: string;
  summary?: string;
  visibility?: string;
  recurringEventId?: string;
  start?: { dateTime?: string; date?: string };
  organizer?: { email?: string; self?: boolean };
  attendees?: {
    email?: string;
    displayName?: string;
    self?: boolean;
    resource?: boolean;
    responseStatus?: string;
  }[];
  conferenceData?: { conferenceId?: string };
};

export interface GoogleApi {
  users(): Promise<GoogleUser[]>;
  conferences(user: string, endedAfter: string): Promise<ConferenceRecord[]>;
  meetingCode(user: string, space: string): Promise<string | undefined>;
  participants(user: string, record: string): Promise<GoogleParticipant[]>;
  transcripts(user: string, record: string): Promise<Artifact[]>;
  entries(user: string, transcript: string): Promise<TranscriptEntry[]>;
  smartNotes(user: string, record: string): Promise<Artifact[]>;
  exportText(user: string, document: string): Promise<string>;
  events(user: string, from: string, to: string): Promise<CalendarEvent[]>;
  /**
   * Turns on transcript and Gemini notes for one Meet space the user owns.
   * `live` is asked right before the change; false leaves the space as it is.
   */
  prepareSpace(
    user: string,
    meetingCode: string,
    live: () => Promise<boolean>,
  ): Promise<void>;
}

export class GoogleError extends Error {
  constructor(
    readonly status: number,
    readonly reason: string,
  ) {
    super(`Google request failed (${status} ${reason}).`);
  }
}

/** One sentence for the Meetings page, with the step that fixes it. */
export function googleProblem(error: unknown, language: Language) {
  if (error instanceof GoogleError) {
    if (
      error.reason === "unauthorized_client" ||
      error.reason === "access_denied"
    )
      return t(language, "serverErrors.googleDelegation");
    if (error.reason === "invalid_grant")
      return t(language, "serverErrors.googleInvalidGrant");
    if (error.status === 403)
      return t(language, "serverErrors.googleForbidden");
    if (error.status === 429)
      return t(language, "serverErrors.googleRateLimited");
    return t(language, "serverErrors.googleStatus", { status: error.status });
  }
  return t(language, "serverErrors.googleUnreachable");
}

const googleProblemKeys = [
  "serverErrors.googleDelegation",
  "serverErrors.googleInvalidGrant",
  "serverErrors.googleForbidden",
  "serverErrors.googleRateLimited",
  "serverErrors.googleUnreachable",
] as const;

/** Localizes a persisted Google Meet problem string into the reader's language. */
export function translateGoogleProblem(
  message: string | null | undefined,
  language: Language,
): string | null {
  if (!message) return null;
  for (const key of googleProblemKeys) {
    if (message === t("de", key) || message === t("en", key))
      return t(language, key);
  }
  const statusMatch =
    /^(?:Google antwortet mit Fehler|Google responded with error) (\d+)\./.exec(
      message,
    );
  if (statusMatch)
    return t(language, "serverErrors.googleStatus", {
      status: Number(statusMatch[1]),
    });
  return message;
}

const hosts = {
  token: "https://oauth2.googleapis.com/token",
  directory: "https://admin.googleapis.com",
  meet: "https://meet.googleapis.com",
  drive: "https://www.googleapis.com",
  calendar: "https://www.googleapis.com",
};

function jwt(
  key: ServiceAccountKey,
  subject: string,
  scopes: string,
  aud: string,
) {
  const now = Math.floor(Date.now() / 1000);
  const encode = (value: unknown) =>
    Buffer.from(JSON.stringify(value)).toString("base64url");
  const body = `${encode({ alg: "RS256", typ: "JWT" })}.${encode({
    iss: key.client_email,
    sub: subject,
    scope: scopes,
    aud,
    iat: now,
    exp: now + 3600,
  })}`;
  const signature = createSign("RSA-SHA256").update(body).sign(key.private_key);
  return `${body}.${signature.toString("base64url")}`;
}

export function createGoogleApi(
  key: ServiceAccountKey,
  admin: string,
  {
    fetcher = fetch,
    base = process.env.NODE_ENV === "production"
      ? undefined
      : process.env.ZACK_GOOGLE_API_BASE,
  }: { fetcher?: typeof fetch; base?: string } = {},
): GoogleApi {
  // A local fake serves every host under one base URL (tests and dev runs).
  const url = (host: keyof typeof hosts, path: string) =>
    base
      ? `${base.replace(/\/$/, "")}/${host}${path}`
      : `${hosts[host]}${path}`;
  const tokens = new Map<string, { token: string; until: number }>();

  async function token(subject: string) {
    const cached = tokens.get(subject);
    if (cached && cached.until > Date.now()) return cached.token;
    const aud = key.token_uri ?? hosts.token;
    const response = await fetcher(base ? url("token", "") : aud, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
        assertion: jwt(key, subject, googleScopes.join(" "), aud),
      }),
      signal: AbortSignal.timeout(20_000),
    });
    const body = (await response.json().catch(() => ({}))) as {
      access_token?: string;
      expires_in?: number;
      error?: string;
    };
    if (!response.ok || !body.access_token)
      throw new GoogleError(response.status, body.error ?? "token");
    tokens.set(subject, {
      token: body.access_token,
      until: Date.now() + ((body.expires_in ?? 3600) - 120) * 1000,
    });
    return body.access_token;
  }

  async function call<T>(
    subject: string,
    host: keyof typeof hosts,
    path: string,
    init: { method?: string; body?: unknown; text?: boolean } = {},
  ): Promise<T> {
    const response = await fetcher(url(host, path), {
      method: init.method ?? "GET",
      headers: {
        authorization: `Bearer ${await token(subject)}`,
        ...(init.body ? { "content-type": "application/json" } : {}),
      },
      body: init.body ? JSON.stringify(init.body) : undefined,
      signal: AbortSignal.timeout(30_000),
    });
    if (!response.ok) {
      const body = (await response.json().catch(() => ({}))) as {
        error?: { status?: string };
      };
      throw new GoogleError(response.status, body.error?.status ?? "request");
    }
    return (init.text ? response.text() : response.json()) as Promise<T>;
  }

  async function pages<T>(
    subject: string,
    host: keyof typeof hosts,
    path: string,
    field: string,
    max = 20,
  ) {
    const items: T[] = [];
    let pageToken: string | undefined;
    for (let page = 0; page < max; page++) {
      const separator = path.includes("?") ? "&" : "?";
      const body = await call<Record<string, unknown>>(
        subject,
        host,
        `${path}${pageToken ? `${separator}pageToken=${encodeURIComponent(pageToken)}` : ""}`,
      );
      items.push(...((body[field] as T[] | undefined) ?? []));
      pageToken = body.nextPageToken as string | undefined;
      if (!pageToken) break;
    }
    return items;
  }

  return {
    async users() {
      const users = await pages<{
        id: string;
        primaryEmail: string;
        name?: { fullName?: string };
        suspended?: boolean;
      }>(
        admin,
        "directory",
        "/admin/directory/v1/users?customer=my_customer&maxResults=200",
        "users",
      );
      return users
        .filter((user) => !user.suspended)
        .map((user) => ({
          id: user.id,
          email: user.primaryEmail.toLowerCase(),
          name: user.name?.fullName ?? user.primaryEmail,
        }));
    },
    conferences(user, endedAfter) {
      const filter = encodeURIComponent(`end_time>="${endedAfter}"`);
      return pages(
        user,
        "meet",
        `/v2/conferenceRecords?pageSize=100&filter=${filter}`,
        "conferenceRecords",
        5,
      );
    },
    async meetingCode(user, space) {
      const body = await call<{ meetingCode?: string }>(
        user,
        "meet",
        `/v2/${space}`,
      );
      return body.meetingCode;
    },
    participants: (user, record) =>
      pages(
        user,
        "meet",
        `/v2/${record}/participants?pageSize=250`,
        "participants",
      ),
    transcripts: (user, record) =>
      pages(user, "meet", `/v2/${record}/transcripts`, "transcripts"),
    entries: (user, transcript) =>
      pages(
        user,
        "meet",
        `/v2/${transcript}/entries?pageSize=100`,
        "transcriptEntries",
        200,
      ),
    smartNotes: (user, record) =>
      pages(user, "meet", `/v2/${record}/smartNotes`, "smartNotes"),
    exportText: (user, document) =>
      call<string>(
        user,
        "drive",
        `/drive/v3/files/${encodeURIComponent(document)}/export?mimeType=text/plain`,
        { text: true },
      ),
    events: (user, from, to) =>
      pages(
        user,
        "calendar",
        `/calendar/v3/calendars/primary/events?singleEvents=true&orderBy=startTime&maxResults=100&timeMin=${encodeURIComponent(from)}&timeMax=${encodeURIComponent(to)}`,
        "items",
        3,
      ),
    async prepareSpace(user, meetingCode, live) {
      const space = await call<{ name: string }>(
        user,
        "meet",
        `/v2/spaces/${encodeURIComponent(meetingCode)}`,
      );
      if (!(await live())) throw new Error("Disconnected meanwhile.");
      const mask = [
        "config.artifactConfig.transcriptionConfig.autoTranscriptionGeneration",
        "config.artifactConfig.smartNotesConfig.autoSmartNotesGeneration",
      ].join(",");
      await call(user, "meet", `/v2/${space.name}?updateMask=${mask}`, {
        method: "PATCH",
        body: {
          config: {
            artifactConfig: {
              transcriptionConfig: { autoTranscriptionGeneration: "ON" },
              smartNotesConfig: { autoSmartNotesGeneration: "ON" },
            },
          },
        },
      });
    },
  };
}

let factory: ((key: ServiceAccountKey, admin: string) => GoogleApi) | undefined;
/** Tests and the local fake replace the HTTP client here. */
export function registerGoogleApi(implementation: typeof factory) {
  factory = implementation;
}
export function googleApi(key: ServiceAccountKey, admin: string) {
  return factory?.(key, admin) ?? createGoogleApi(key, admin);
}
