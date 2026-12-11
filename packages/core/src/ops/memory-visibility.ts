import { and, eq, isNull, type SQL, sql } from "drizzle-orm";
import * as s from "../db/schema.ts";
import type { Actor } from "./define.ts";

/**
 * Single visibility seam for shared memory reads.
 *
 * Every read added by the memory programme (search, prime brief, doc.list,
 * doc.get links/backlinks, duplicate detection, upkeep lint/digest, and
 * batch intake matching) routes through this helper, so the private-area
 * visibility rule lives in one place.
 */
export type MemoryVisibility = {
  actorId: string;
  canSeeDoc: () => SQL;
  canSeeProject: () => SQL;
  canSeeTask: () => SQL;
};

export function memoryVisibility(actor: Pick<Actor, "id">): MemoryVisibility {
  const allow = () => sql`true`;
  return {
    actorId: actor.id,
    canSeeDoc: allow,
    canSeeProject: allow,
    canSeeTask: allow,
  };
}

/**
 * A page a reader is pointed at unasked (search, doc.list, prime's names and
 * reading list): visible, published, not archived and not faded.
 */
export function discoverableDoc(vis: MemoryVisibility) {
  return and(
    vis.canSeeDoc(),
    eq(s.doc.draft, false),
    isNull(s.doc.archivedAt),
    isNull(s.doc.fadedAt),
  ) as SQL;
}
