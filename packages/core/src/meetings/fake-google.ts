import { createPublicKey, createVerify, type KeyObject } from "node:crypto";

/**
 * A local Google Workspace for tests and dev runs: the Directory, Meet,
 * Drive export and Calendar endpoints Zack calls, in their documented JSON
 * shapes, behind one base URL (`ZACK_GOOGLE_API_BASE`). Tokens are issued
 * only for a JWT signed by the registered service-account key.
 */
type User = { id: string; email: string; name: string };
type Fake = {
  record: {
    name: string;
    startTime: string;
    endTime?: string;
    space: string;
    organizer: string;
  };
  meetingCode: string;
  participants: {
    name: string;
    signedinUser?: { user: string; displayName: string };
    anonymousUser?: { displayName: string };
  }[];
  transcript?: {
    state: string;
    entries: { participant: string; text: string }[];
  };
  notes?: { state: string; document: string; text: string };
};
type Event = {
  owner: string;
  event: Record<string, unknown> & { start: { dateTime: string } };
};

export class FakeGoogleWorkspace {
  users: User[] = [];
  meetings: Fake[] = [];
  events: Event[] = [];
  patched: string[] = [];
  calls: string[] = [];
  /** Paths (prefixes) that answer 503, to test an incomplete observation. */
  failing: string[] = [];
  /** Runs before a request is answered, to test what happens meanwhile. */
  onCall?: (url: URL) => Promise<void> | void;
  private key?: KeyObject;
  private tokens = new Map<string, string>();
  private counter = 0;
  // Real record IDs never repeat; neither do the fake's across restarts.
  private readonly run = Math.random().toString(36).slice(2, 8);

  constructor(readonly domain = "example.test") {}

  trust(privateKeyPem: string) {
    this.key = createPublicKey(privateKeyPem);
  }
  addUser(email: string, name: string) {
    const user = { id: String(100 + this.users.length), email, name };
    this.users.push(user);
    return user;
  }
  user(email: string) {
    const user = this.users.find((candidate) => candidate.email === email);
    if (!user) throw new Error(`Unknown fake user ${email}`);
    return user;
  }

  /** A conference with its participants; lines are [speaker email or guest name, text]. */
  addMeeting(input: {
    organizer: string;
    code: string;
    start: string;
    end?: string;
    people: string[];
    lines?: [string, string][];
    notes?: string;
    transcriptState?: string;
    notesState?: string;
  }) {
    const id = `rec${this.run}${++this.counter}`;
    const participants = input.people.map((person, index) => {
      const member = this.users.find((user) => user.email === person);
      return member
        ? {
            name: `conferenceRecords/${id}/participants/p${index}`,
            signedinUser: {
              user: `users/${member.id}`,
              displayName: member.name,
            },
          }
        : {
            name: `conferenceRecords/${id}/participants/p${index}`,
            anonymousUser: { displayName: person },
          };
    });
    const meeting: Fake = {
      record: {
        name: `conferenceRecords/${id}`,
        startTime: input.start,
        endTime: input.end,
        space: `spaces/space-${input.code}`,
        organizer: input.organizer,
      },
      meetingCode: input.code,
      participants,
      ...(input.lines
        ? {
            transcript: {
              state: input.transcriptState ?? "FILE_GENERATED",
              entries: input.lines.map(([person, text]) => ({
                participant:
                  participants[input.people.indexOf(person)]?.name ?? "",
                text,
              })),
            },
          }
        : {}),
      ...(input.notes !== undefined
        ? {
            notes: {
              state: input.notesState ?? "FILE_GENERATED",
              document: `doc-${id}`,
              text: input.notes,
            },
          }
        : {}),
    };
    this.meetings.push(meeting);
    return meeting;
  }
  addEvent(owner: string, event: Event["event"]) {
    this.events.push({ owner, event });
  }

  private verify(assertion: string) {
    const [header, payload, signature] = assertion.split(".");
    if (!this.key || !header || !payload || !signature) return undefined;
    const ok = createVerify("RSA-SHA256")
      .update(`${header}.${payload}`)
      .verify(this.key, Buffer.from(signature, "base64url"));
    if (!ok) return undefined;
    return JSON.parse(Buffer.from(payload, "base64url").toString()) as {
      sub: string;
      scope: string;
    };
  }

  async handle(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const path = url.pathname.replace(/^\/+/, "/");
    this.calls.push(`${request.method} ${path}`);
    if (path === "/token") {
      const form = new URLSearchParams(await request.text());
      const claims = this.verify(form.get("assertion") ?? "");
      if (!claims)
        return Response.json({ error: "invalid_grant" }, { status: 400 });
      if (!this.users.some((user) => user.email === claims.sub))
        return Response.json({ error: "invalid_grant" }, { status: 400 });
      const token = `fake-${++this.counter}`;
      this.tokens.set(token, claims.sub);
      return Response.json({ access_token: token, expires_in: 3600 });
    }
    const subject = this.tokens.get(
      (request.headers.get("authorization") ?? "").replace(/^Bearer /, ""),
    );
    if (!subject)
      return Response.json(
        { error: { status: "UNAUTHENTICATED" } },
        { status: 401 },
      );
    await this.onCall?.(url);
    if (this.failing.some((prefix) => path.startsWith(prefix)))
      return Response.json(
        { error: { status: "UNAVAILABLE" } },
        { status: 503 },
      );
    const json = (body: unknown) => Response.json(body);
    const notFound = () =>
      Response.json({ error: { status: "NOT_FOUND" } }, { status: 404 });

    if (path === "/directory/admin/directory/v1/users")
      return json({
        users: this.users.map((user) => ({
          id: user.id,
          primaryEmail: user.email,
          name: { fullName: user.name },
        })),
      });
    if (path === "/meet/v2/conferenceRecords") {
      const filter = url.searchParams.get("filter") ?? "";
      const after = /end_time>="([^"]+)"/.exec(filter)?.[1];
      return json({
        conferenceRecords: this.meetings
          .filter(
            (meeting) =>
              meeting.record.organizer === subject &&
              (!after ||
                (meeting.record.endTime && meeting.record.endTime >= after)),
          )
          .map(({ record: { organizer: _organizer, ...record } }) => record),
      });
    }
    const meeting = this.meetings.find((item) =>
      path.startsWith(`/meet/v2/${item.record.name}/`),
    );
    const rest = meeting
      ? path.slice(`/meet/v2/${meeting.record.name}`.length)
      : "";
    if (meeting && rest === "/participants")
      return json({ participants: meeting.participants });
    if (meeting && rest === "/transcripts")
      return json({
        transcripts: meeting.transcript
          ? [
              {
                name: `${meeting.record.name}/transcripts/t1`,
                state: meeting.transcript.state,
              },
            ]
          : [],
      });
    if (meeting && rest === "/transcripts/t1/entries")
      return json({
        transcriptEntries: meeting.transcript?.entries ?? [],
      });
    if (meeting && rest === "/smartNotes")
      return json({
        smartNotes: meeting.notes
          ? [
              {
                name: `${meeting.record.name}/smartNotes/n1`,
                state: meeting.notes.state,
                docsDestination: { document: meeting.notes.document },
              },
            ]
          : [],
      });
    const space = /^\/meet\/v2\/spaces\/([^/]+)$/.exec(path)?.[1];
    if (space) {
      const owned = this.meetings.find(
        (item) =>
          item.record.space === `spaces/${space}` || item.meetingCode === space,
      );
      if (request.method === "PATCH") {
        this.patched.push(
          `${subject} ${space} ${url.searchParams.get("updateMask")}`,
        );
        return json({ name: `spaces/${space}` });
      }
      const code = owned?.meetingCode ?? space.replace(/^space-/, "");
      return json({
        name: `spaces/space-${code}`,
        meetingCode: code,
      });
    }
    const exported = /^\/drive\/drive\/v3\/files\/([^/]+)\/export$/.exec(path);
    if (exported) {
      const notes = this.meetings.find(
        (item) => item.notes?.document === decodeURIComponent(exported[1]),
      )?.notes;
      return notes ? new Response(notes.text) : notFound();
    }
    if (path === "/calendar/calendar/v3/calendars/primary/events") {
      const from = url.searchParams.get("timeMin") ?? "";
      const to = url.searchParams.get("timeMax") ?? "9999";
      return json({
        items: this.events
          .filter(
            (item) =>
              item.owner === subject &&
              item.event.start.dateTime >= from &&
              item.event.start.dateTime <= to,
          )
          .map((item) => item.event),
      });
    }
    return notFound();
  }
}
