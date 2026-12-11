import { and, eq, isNull } from "drizzle-orm";
import type { Db } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { Audit } from "../events.ts";
import { formatNoticeEntry, type NoticeEntry } from "../inbox-copy.ts";
import { languageOfActor, resolvedWorkspaceLanguage } from "../language.ts";

/** Identity of the background AI module in the audit history. */
export function systemAudit(db: Db, at: Date, op: string) {
  return new Audit(db, {
    actorId: null,
    via: "system",
    at: at.toISOString(),
    op,
    proposed: false,
  });
}

function sameNotice(a: NoticeEntry, b: NoticeEntry) {
  return JSON.stringify(a) === JSON.stringify(b);
}

/**
 * Tells the workspace owners one sentence in their Inbox. While an earlier AI
 * notice is still unread, the new sentence joins it (at most three), so the
 * Inbox holds one card about background AI, never a feed.
 */
export async function noticeOwners(
  db: Db,
  notice: string | NoticeEntry,
  at: Date,
) {
  const entry: NoticeEntry =
    typeof notice === "string" ? { kind: "text", text: notice } : notice;
  const owners = await db
    .select()
    .from(s.actor)
    .where(
      and(
        eq(s.actor.role, "owner"),
        eq(s.actor.kind, "human"),
        isNull(s.actor.disabledAt),
        isNull(s.actor.removedAt),
      ),
    );
  const audit = systemAudit(db, at, "ai.notice");
  for (const owner of owners) {
    const ownerLanguage = await languageOfActor(db, owner);
    const [open] = await db
      .select()
      .from(s.inboxItem)
      .where(
        and(
          eq(s.inboxItem.actorId, owner.id),
          eq(s.inboxItem.kind, "notice"),
          isNull(s.inboxItem.clearedAt),
        ),
      )
      .limit(1);
    if (open) {
      const existingEntries = Array.isArray(open.meta?.notices)
        ? (open.meta.notices as NoticeEntry[])
        : (open.title ?? "")
            .split(/(?<=\.)\s+/u)
            .filter(Boolean)
            .map((text): NoticeEntry => ({ kind: "text", text }));
      const merged = existingEntries.some((item) => sameNotice(item, entry))
        ? existingEntries
        : [...existingEntries, entry].slice(-3);
      const title = merged
        .map((item) => formatNoticeEntry(item, ownerLanguage))
        .join(" ");
      if (
        title !== open.title ||
        JSON.stringify(merged) !== JSON.stringify(open.meta?.notices)
      )
        await audit.update("inbox_item", open, {
          title,
          meta: { ...(open.meta ?? {}), notices: merged },
        });
    } else {
      await audit.insert("inbox_item", {
        actorId: owner.id,
        kind: "notice",
        title: formatNoticeEntry(entry, ownerLanguage),
        meta: { notices: [entry] },
      });
    }
  }
  await audit.flush(
    formatNoticeEntry(entry, await resolvedWorkspaceLanguage(db)),
  );
}
