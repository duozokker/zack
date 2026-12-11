import {
  type Extractor,
  isAreaOn,
  type Language,
  type MeetingArrival,
  receiveMeeting,
  resolvedWorkspaceLanguage,
  schema,
} from "@zack/core";
import { type PlainKey, t } from "@zack/i18n";
import { and, eq } from "drizzle-orm";
import {
  SlackApiError,
  type SlackClient,
  type SlackUser,
  slackClient,
} from "./client";
import type { SlackConfig } from "./config";
import type { Runtime } from "./conversation";
import { createUserLookup, slackLanguage } from "./identity";
import { RetryLater } from "./outbox";

/**
 * Slack huddles. Slack posts a `huddle_thread` message whose `room` lists
 * who took part; when AI notes run, the notes (with the transcript, where
 * the admin allows it) arrive as a canvas in that thread. Zack reads the
 * canvas with `canvases.getContent`. There is no public transcript API.
 * Huddles in DMs are invisible to a bot: sharing the notes canvas with Zack
 * in a DM brings them in.
 */
export type HuddleRoom = {
  id?: string;
  name?: string;
  date_start?: number;
  date_end?: number;
  has_ended?: boolean;
  participants?: string[];
  participant_history?: string[];
  created_by?: string;
  attached_file_ids?: string[];
};
export type HuddlePayload = {
  kind: "huddle";
  team: string;
  channel: string;
  root: string;
  room?: HuddleRoom;
};
export type HuddleSharePayload = {
  kind: "huddle_share";
  team: string;
  channel: string;
  user: string;
  ts: string;
  files: string[];
};

/** How long Zack looks for the notes canvas after a huddle ends. */
const notesWindowSeconds = 30 * 60;

export const isCanvas = (file: { filetype?: unknown; pretty_type?: unknown }) =>
  file.filetype === "canvas" ||
  file.filetype === "quip" ||
  file.pretty_type === "Canvas";

/** Connected, and the Meetings area is on: otherwise nothing is read or sent. */
async function connection(runtime: Runtime) {
  if (!(await isAreaOn(runtime.db, "meetings"))) return undefined;
  const [row] = await runtime.db
    .select()
    .from(schema.meetingConnection)
    .where(eq(schema.meetingConnection.provider, "slack"));
  return row?.enabled ? row : undefined;
}

/** The connection's problem is shown to the whole workspace: its language. */
async function report(runtime: Runtime, problem: PlainKey | null) {
  await runtime.db
    .update(schema.meetingConnection)
    .set({
      problem: problem
        ? t(await resolvedWorkspaceLanguage(runtime.db), problem)
        : null,
      checkedAt: new Date().toISOString(),
    })
    .where(eq(schema.meetingConnection.provider, "slack"));
}

function scopeProblem(error: unknown): PlainKey | undefined {
  if (!(error instanceof SlackApiError)) return undefined;
  if (error.code === "missing_scope" || error.code === "no_permission")
    return "serverSlack.huddleScopes";
  if (error.code === "canvas_disabled_user_team")
    return "serverSlack.canvasesOff";
  return undefined;
}

async function canvasText(client: SlackClient, id: string) {
  try {
    const { content } = await client.call<{ content: string }>(
      "canvases.getContent",
      { canvas_id: id, content_type: "markdown" },
    );
    return content;
  } catch (error) {
    // Not visible to Zack (yet): the notes are still being written or private.
    if (error instanceof SlackApiError && error.code === "canvas_not_found")
      return undefined;
    throw error;
  }
}

async function people(
  client: SlackClient,
  team: string,
  ids: string[],
  language: Language,
): Promise<MeetingArrival["participants"]> {
  const result: MeetingArrival["participants"] = [];
  for (const id of [...new Set(ids)].slice(0, 50)) {
    const user = (await client.user(id).catch(() => undefined)) as
      | (SlackUser & { is_restricted?: boolean; is_ultra_restricted?: boolean })
      | undefined;
    if (!user || user.is_bot) continue;
    const external =
      !!user.is_stranger ||
      !!user.is_restricted ||
      !!user.is_ultra_restricted ||
      (!!user.team_id && user.team_id !== team);
    result.push({
      name:
        user.profile?.real_name ||
        user.real_name ||
        user.profile?.display_name ||
        t(language, "serverSlack.unknownPerson"),
      slackUserId: id,
      ...(user.profile?.email && !external
        ? { email: user.profile.email.toLowerCase() }
        : {}),
      ...(external ? { external: true } : {}),
    });
  }
  return result;
}

/** The channel's name, for the meeting's title. */
async function channelInfo(
  client: SlackClient,
  channel: string,
  language: Language,
) {
  try {
    const { channel: info } = await client.call<{
      channel: {
        name?: string;
        is_im?: boolean;
        is_mpim?: boolean;
        is_private?: boolean;
      };
    }>("conversations.info", { channel });
    if (info.is_im || info.is_mpim)
      return t(language, "serverSlack.groupHuddle");
    return info.name && !info.is_private
      ? t(language, "serverSlack.channelHuddle", { name: info.name })
      : t(language, "serverSlack.huddle");
  } catch (error) {
    if (scopeProblem(error)) throw error;
    return t(language, "serverSlack.huddle");
  }
}

/** A huddle started or ended in a channel Zack is in. */
export async function runHuddle(
  runtime: Runtime,
  config: SlackConfig,
  payload: HuddlePayload,
  extractor?: Extractor,
) {
  const linked = await connection(runtime);
  if (!linked) return;
  const client = slackClient(config);
  const externalId = `${payload.channel}:${payload.root}`;
  const [known] = await runtime.db
    .select()
    .from(schema.meeting)
    .where(
      and(
        eq(schema.meeting.provider, "slack"),
        eq(schema.meeting.externalId, externalId),
      ),
    );
  const room = payload.room ?? (known?.meta.room as HuddleRoom | undefined);
  if (!room) return;
  // A huddle's meeting is shared with the workspace: worded in its language.
  const language = await resolvedWorkspaceLanguage(runtime.db);
  try {
    if (!room.has_ended) return;
    const replies = await client
      .thread(payload.channel, payload.root)
      .catch(() => []);
    const canvases = new Set(room.attached_file_ids ?? []);
    for (const message of replies)
      for (const file of message.files ?? [])
        if (isCanvas(file as { filetype?: unknown })) canvases.add(file.id);
    const documents: MeetingArrival["documents"] = [];
    for (const id of canvases) {
      const text = await canvasText(client, id);
      if (text?.trim()) documents.push({ name: id, kind: "notes", text });
    }
    const ended = room.date_end ?? Date.now() / 1000;
    const waiting =
      !documents.length && Date.now() / 1000 - ended < notesWindowSeconds;
    const title =
      room.name?.trim() ||
      (await channelInfo(client, payload.channel, language));
    const participants = await people(
      client,
      payload.team,
      room.participant_history ?? room.participants ?? [],
      language,
    );
    const now = new Date();
    await receiveMeeting(
      { db: runtime.db, bus: runtime.bus, now, extractor },
      {
        provider: "slack",
        externalId,
        series: { key: payload.channel },
        title,
        startedAt: new Date((room.date_start ?? ended) * 1000).toISOString(),
        endedAt: new Date(ended * 1000).toISOString(),
        participants,
        // Whoever started the huddle owns it if they use Zack.
        ...(room.created_by
          ? {
              organizer: {
                slackUserId: room.created_by,
                email: participants.find(
                  (person) => person.slackUserId === room.created_by,
                )?.email,
              },
            }
          : {}),
        connection: String(linked.config.connectedAt ?? ""),
        documents,
        pending: waiting ? 1 : 0,
        meta: { room, channel: payload.channel },
      },
    );
    await report(runtime, null);
    // The notes canvas follows the end of the huddle by a minute or two.
    if (waiting) throw new RetryLater(90);
  } catch (error) {
    const problem = scopeProblem(error);
    if (!problem) throw error;
    await report(runtime, problem);
  }
}

/**
 * Someone shared a canvas with Zack in a DM: notes of a DM huddle (or any
 * meeting notes). The meeting is the sharer's; names in the canvas text are
 * text, not people. A canvas that is already someone else's meeting does
 * nothing, and the reply is the same.
 */
export async function runHuddleShare(
  runtime: Runtime,
  config: SlackConfig,
  payload: HuddleSharePayload,
  extractor?: Extractor,
) {
  const client = slackClient(config);
  // The Meetings area is off: Zack says nothing at all.
  if (!(await isAreaOn(runtime.db, "meetings"))) return;
  const linked = await connection(runtime);
  const lookup = createUserLookup(runtime.db, client, config, payload.team);
  const { actor } = await lookup(payload.user).catch(() => ({
    actor: undefined,
  }));
  // The replies, and the meeting this DM creates, are the sharer's: their
  // language for the fallback title and unknown participants too.
  const language = await slackLanguage(runtime.db, actor);
  const reply = (key: PlainKey) =>
    client
      .post({ channel: payload.channel, text: t(language, key) })
      .catch(() => undefined);
  if (!linked) {
    await reply("serverSlack.huddleNotesOff");
    return;
  }
  if (!actor) return;
  for (const id of payload.files.slice(0, 3)) {
    let text: string | undefined;
    try {
      text = await canvasText(client, id);
    } catch (error) {
      const problem = scopeProblem(error);
      if (!problem) throw error;
      await report(runtime, problem);
      await reply(problem);
      return;
    }
    if (!text?.trim()) {
      await reply("serverSlack.canvasUnreadable");
      continue;
    }
    const heading = /^#\s+(.+)$/mu.exec(text)?.[1]?.trim();
    const sharedAt = new Date(Number(payload.ts) * 1000);
    const title = (heading || t(language, "serverSlack.huddleNotes")).slice(
      0,
      200,
    );
    const participants = await people(
      client,
      payload.team,
      [payload.user],
      language,
    );
    await receiveMeeting(
      { db: runtime.db, bus: runtime.bus, now: new Date(), extractor },
      {
        provider: "slack",
        externalId: `canvas:${id}`,
        title,
        startedAt: sharedAt.toISOString(),
        endedAt: sharedAt.toISOString(),
        participants,
        owner: actor.id,
        connection: String(linked.config.connectedAt ?? ""),
        documents: [{ name: id, kind: "notes", text }],
        pending: 0,
        meta: { channel: payload.channel },
      },
    );
    // The same words for everyone, whatever became of the canvas.
    await reply("serverSlack.received");
  }
}
