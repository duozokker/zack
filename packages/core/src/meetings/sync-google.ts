import { and, eq, inArray, isNull, sql } from "drizzle-orm";
import { writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import type { MeetingArrival, MeetingDocument, MeetingEnv } from "./arrive.ts";
import { receiveMeeting } from "./arrive.ts";
import { unseal } from "./credentials.ts";
import {
  type CalendarEvent,
  type GoogleApi,
  GoogleError,
  type GoogleParticipant,
  googleApi,
  googleProblem,
  type ServiceAccountKey,
} from "./google.ts";

const lookbackDays = 3;
const recheckHours = 6;
const done = new Set([
  "ready",
  "skipped",
  "agent",
  "processing",
  "asking",
  "empty",
]);

function participantName(person: GoogleParticipant) {
  return (
    person.signedinUser?.displayName ??
    person.anonymousUser?.displayName ??
    person.phoneUser?.displayName ??
    "Unbekannt"
  );
}

export async function googleConnection(env: Pick<MeetingEnv, "db">) {
  const [connection] = await env.db
    .select()
    .from(s.meetingConnection)
    .where(eq(s.meetingConnection.provider, "google"));
  if (!connection?.enabled || !connection.secret) return undefined;
  const key = JSON.parse(unseal(connection.secret)) as ServiceAccountKey;
  const admin = String(connection.config.admin);
  return { connection, api: googleApi(key, admin), admin };
}

function eventTitle(event: CalendarEvent | undefined, start: string) {
  if (event?.summary) return event.summary;
  const when = new Intl.DateTimeFormat("de-DE", {
    dateStyle: "medium",
    timeStyle: "short",
    timeZone: process.env.ZACK_TZ ?? "Europe/Berlin",
  }).format(new Date(start));
  return `Google Meet am ${when}`;
}

/**
 * Reads every Workspace member's ended meetings of the last days, their
 * transcripts and Gemini notes, and upcoming calendar meetings. Polling the
 * Meet REST API needs no Pub/Sub topic or subscription renewal; Google lists
 * "retrieve events on a periodic basis" as the alternative to subscriptions.
 */
export async function syncGoogle(env: MeetingEnv) {
  const google = await googleConnection(env);
  if (!google) return { meetings: 0 };
  const { connection, api, admin } = google;
  const generation = String(connection.config.connectedAt ?? "");
  const domain = admin.split("@")[1]?.toLowerCase();
  let problem: string | null = null;
  let meetings = 0;
  try {
    const users = await api.users();
    const byId = new Map(users.map((user) => [`users/${user.id}`, user]));
    const since = new Date(
      env.now.getTime() - lookbackDays * 86_400_000,
    ).toISOString();
    for (const user of users) {
      const records = await api.conferences(user.email, since);
      if (!records.length) continue;
      const known = await env.db
        .select({
          externalId: s.meeting.externalId,
          state: s.meeting.state,
          pending: s.meeting.pending,
        })
        .from(s.meeting)
        .where(
          and(
            eq(s.meeting.provider, "google"),
            inArray(
              s.meeting.externalId,
              records.map((record) => record.name),
            ),
          ),
        );
      let calendar: CalendarEvent[] | undefined;
      for (const record of records) {
        if (!record.endTime) continue;
        const previous = known.find((row) => row.externalId === record.name);
        // A finished meeting is looked at again for some hours: a notes
        // document can still appear after the transcript was processed.
        if (
          previous &&
          done.has(previous.state) &&
          previous.pending === 0 &&
          env.now.getTime() - Date.parse(record.endTime) >
            recheckHours * 3_600_000
        )
          continue;
        try {
          // A failed lookup is not "not private": it is unknown.
          const [code, people, transcripts, notes] = await Promise.all([
            api.meetingCode(user.email, record.space).catch(() => undefined),
            api.participants(user.email, record.name),
            api.transcripts(user.email, record.name),
            api.smartNotes(user.email, record.name).catch(() => []),
          ]);
          calendar ??= await api
            .events(
              user.email,
              new Date(
                env.now.getTime() - lookbackDays * 86_400_000 - 86_400_000,
              ).toISOString(),
              env.now.toISOString(),
            )
            .catch(() => []);
          const event = calendar.find(
            (item) => code && item.conferenceData?.conferenceId === code,
          );
          const names = new Map(
            people.map((person) => [person.name, participantName(person)]),
          );
          const documents: MeetingDocument[] = [];
          let pending = 0;
          for (const transcript of transcripts) {
            if (transcript.state !== "FILE_GENERATED") {
              pending++;
              continue;
            }
            const entries = await api.entries(user.email, transcript.name);
            documents.push({
              name: transcript.name,
              kind: "transcript",
              text: entries
                .filter((entry) => entry.text?.trim())
                .map(
                  (entry) =>
                    `${names.get(entry.participant ?? "") ?? "Unbekannt"}: ${entry.text?.trim()}`,
                )
                .join("\n"),
            });
          }
          for (const note of notes) {
            if (note.state !== "FILE_GENERATED") {
              pending++;
              continue;
            }
            // Read again while the meeting is looked at: a revised document
            // (same name, other text) is read once more.
            if (!note.docsDestination?.document) continue;
            documents.push({
              name: note.name,
              kind: "notes",
              text: await api.exportText(
                user.email,
                note.docsDestination.document,
              ),
            });
          }
          const attendeeEmails = (event?.attendees ?? [])
            .filter((attendee) => !attendee.resource && attendee.email)
            .map((attendee) => attendee.email?.toLowerCase() ?? "");
          const participants: MeetingArrival["participants"] = people.map(
            (person) => {
              const member = person.signedinUser
                ? byId.get(person.signedinUser.user)
                : undefined;
              return {
                name: member?.name ?? participantName(person),
                ...(member ? { email: member.email } : {}),
                // Anyone not in the directory (guest, phone, anonymous) is external.
                ...(member ? {} : { external: true }),
              };
            },
          );
          for (const email of attendeeEmails)
            if (
              domain &&
              !email.endsWith(`@${domain}`) &&
              !participants.some((p) => p.email === email)
            )
              participants.push({ name: email, email, external: true });
          const arrival: MeetingArrival = {
            provider: "google",
            externalId: record.name,
            ...(code ? { series: { key: code } } : {}),
            title: eventTitle(event, record.startTime),
            startedAt: record.startTime,
            endedAt: record.endTime,
            participants,
            private:
              event?.visibility === "private" ||
              event?.visibility === "confidential",
            // No event found (a lookup failed, or none matched) is unknown.
            privacyUnknown: !event,
            // The space's owner organised it: theirs if they use Zack.
            organizer: { email: user.email },
            documents,
            pending,
            meta: { organizer: user.email },
            connection: generation,
          };
          await receiveMeeting(env, arrival);
          meetings++;
        } catch (error) {
          // A record or document that vanished must not stop everyone else's meetings.
          if (!(error instanceof GoogleError && error.status === 404))
            throw error;
          console.warn(
            "Zack skipped a Google meeting it could not read (404).",
          );
        }
      }
    }
    await syncCalendars(env, api, users, connection.id, generation);
  } catch (error) {
    problem = googleProblem(error, await resolvedWorkspaceLanguage(env.db));
    console.warn("Zack Google sync failed.", problem);
  }
  // Only the connection this sync read with: a replacement keeps its own state.
  await env.db
    .update(s.meetingConnection)
    .set({ problem, checkedAt: env.now.toISOString() })
    .where(current(connection.id, generation));
  return { meetings, problem };
}

/** The connection is still the one a sync started with (not disconnected or replaced). */
const current = (id: string, generation: string) =>
  and(
    eq(s.meetingConnection.id, id),
    eq(s.meetingConnection.enabled, true),
    sql`coalesce(${s.meetingConnection.config}->>'connectedAt', '') = ${generation}`,
  );
async function stillConnected(
  env: Pick<MeetingEnv, "db">,
  id: string,
  generation: string,
) {
  const [row] = await env.db
    .select({ id: s.meetingConnection.id })
    .from(s.meetingConnection)
    .where(current(id, generation));
  return !!row;
}

/**
 * Transcript and Gemini notes on by default for the spaces of tomorrow's
 * meetings that people who use Zack organise (also for recurring meetings
 * created before the admin setting). Each space is changed once; nothing
 * about the meeting is stored. The connection is checked again right before
 * Google is changed and before the space is recorded.
 */
async function syncCalendars(
  env: MeetingEnv,
  api: GoogleApi,
  users: { email: string }[],
  connectionId: string,
  generation: string,
) {
  const actors = await env.db
    .select({
      id: s.actor.id,
      email: sql<string>`lower(coalesce(${s.user.email}, ${s.actor.inviteEmail}))`,
    })
    .from(s.actor)
    .leftJoin(s.user, eq(s.user.id, s.actor.userId))
    .where(and(eq(s.actor.kind, "human"), isNull(s.actor.disabledAt)));
  const to = new Date(env.now.getTime() + 24 * 3_600_000).toISOString();
  const live = () => stillConnected(env, connectionId, generation);
  for (const user of users) {
    const actor = actors.find((row) => row.email === user.email);
    if (!actor) continue;
    const events = await api.events(user.email, env.now.toISOString(), to);
    for (const event of events) {
      const code = event.conferenceData?.conferenceId;
      if (!code || event.status === "cancelled" || !event.organizer?.self)
        continue;
      const [done] = await env.db
        .select({ id: s.meetSpace.id })
        .from(s.meetSpace)
        .where(eq(s.meetSpace.code, code));
      if (done) continue;
      if (!(await live())) return;
      const changed = await api
        .prepareSpace(user.email, code, live)
        .then(() => true)
        .catch(() => false);
      if (!changed) continue;
      const recorded = await writeTransaction(env.db, async (db) => {
        const [held] = await db
          .select({ id: s.meetingConnection.id })
          .from(s.meetingConnection)
          .where(current(connectionId, generation))
          .for("share");
        if (!held) return false;
        await db
          .insert(s.meetSpace)
          .values({ code, actorId: actor.id })
          .onConflictDoNothing();
        return true;
      });
      if (!recorded) return;
    }
  }
}
