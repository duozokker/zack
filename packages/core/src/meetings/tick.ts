import { and, eq, isNull, lt, sql } from "drizzle-orm";
import { isAreaOn } from "../areas.ts";
import * as s from "../db/schema.ts";
import { type MeetingEnv, scrubHistory, settleMeetings } from "./arrive.ts";
import { meetingSettings } from "./settings.ts";
import { syncGoogle } from "./sync-google.ts";

const googleEvery = 2 * 60_000;
const purgeEvery = 6 * 3_600_000;
let lastGoogle = 0;
let lastPurge = 0;
let running = false;

/** The meeting scheduler, run every minute by the server runtime. */
export async function meetingTick(env: MeetingEnv) {
  if (running) return;
  running = true;
  try {
    const now = env.now.getTime();
    // With the Meetings area off nothing arrives; retention still purges old
    // transcripts, also those pasted without any platform connected.
    if (await isAreaOn(env.db, "meetings")) {
      if (now - lastGoogle >= googleEvery) {
        lastGoogle = now;
        await syncGoogle(env);
      }
      await settleMeetings(env);
    }
    if (now - lastPurge >= purgeEvery) {
      lastPurge = now;
      await purgeTranscripts(env);
    }
  } finally {
    running = false;
  }
}

/** Raw meeting text expires; summaries, tasks and timeline entries stay. */
export async function purgeTranscripts(env: Pick<MeetingEnv, "db" | "now">) {
  const { transcriptDays } = await meetingSettings(env.db);
  const cutoff = new Date(
    env.now.getTime() - transcriptDays * 86_400_000,
  ).toISOString();
  const expired = await env.db
    .select({ id: s.source.id, meta: s.source.meta })
    .from(s.source)
    .innerJoin(s.meeting, eq(s.meeting.sourceId, s.source.id))
    .where(
      and(
        lt(s.source.occurredAt, cutoff),
        isNull(sql`${s.source.meta}->>'textPurgedAt'`),
      ),
    );
  for (const source of expired) {
    await env.db
      .update(s.source)
      .set({
        text: "",
        meta: { ...source.meta, textPurgedAt: env.now.toISOString() },
      })
      .where(eq(s.source.id, source.id));
    await scrubHistory(env.db, "source", source.id, "text");
  }
  return expired.length;
}
