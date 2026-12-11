import { type Db, isAreaOn, schema } from "@zack/core";
import { eq } from "drizzle-orm";
import type { Block, SlackClient } from "./client";

export class RetryLater extends Error {
  constructor(readonly seconds = 3) {
    super("Retry later."); // i18n-ignore
  }
}

export async function requireSlackDelivery(db: Db) {
  if (!(await isAreaOn(db, "slack"))) throw new RetryLater();
}

/**
 * Posts a message at most once per key. The key is claimed before posting and
 * carried in the message metadata, so after a crash between Slack's reply and
 * our write the earlier message is found instead of posted again.
 */
export async function postOnce(
  db: Db,
  client: SlackClient,
  key: string,
  message: {
    channel: string;
    thread_ts?: string;
    text: string;
    blocks?: Block[];
  },
) {
  await requireSlackDelivery(db);
  const [existing] = await db
    .select()
    .from(schema.slackPost)
    .where(eq(schema.slackPost.key, key));
  if (existing?.ts) return existing.ts;
  if (existing) {
    const found = await findPosted(client, message, key, existing.createdAt);
    if (found) {
      await db
        .update(schema.slackPost)
        .set({ ts: found })
        .where(eq(schema.slackPost.key, key));
      return found;
    }
  } else {
    const claimed = await db
      .insert(schema.slackPost)
      .values({ key, channel: message.channel })
      .onConflictDoNothing()
      .returning();
    if (!claimed.length) throw new RetryLater();
  }
  await requireSlackDelivery(db);
  const ts = await client.post({
    ...message,
    metadata: { event_type: "zack_post", event_payload: { key } },
  });
  await db
    .update(schema.slackPost)
    .set({ ts })
    .where(eq(schema.slackPost.key, key));
  return ts;
}

async function findPosted(
  client: SlackClient,
  message: { channel: string; thread_ts?: string },
  key: string,
  claimedAt: string,
) {
  const messages = message.thread_ts
    ? await client.thread(message.channel, message.thread_ts, true)
    : await client.history(
        message.channel,
        String(new Date(claimedAt).getTime() / 1000 - 5),
      );
  return messages.find((item) => item.metadata?.event_payload?.key === key)?.ts;
}

/** Remembers that an idempotent side effect (stream, unfurl, view) happened. */
export async function once(
  db: Db,
  key: string,
  channel: string,
  effect: () => Promise<unknown>,
) {
  await requireSlackDelivery(db);
  const [existing] = await db
    .select()
    .from(schema.slackPost)
    .where(eq(schema.slackPost.key, key));
  if (existing?.ts) return existing.ts;
  if (!existing)
    await db
      .insert(schema.slackPost)
      .values({ key, channel })
      .onConflictDoNothing();
  await requireSlackDelivery(db);
  const result = await effect();
  const ts = typeof result === "string" && result ? result : "done";
  await db
    .update(schema.slackPost)
    .set({ ts })
    .where(eq(schema.slackPost.key, key));
  return ts;
}
