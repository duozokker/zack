import { randomUUID } from "node:crypto";
import { eq, sql } from "drizzle-orm";
import type { Db } from "../db/index.ts";
import * as s from "../db/schema.ts";
import type { Audit } from "../events.ts";

const systemHandle = "zack-ki";
const systemName = "Zack KI";
/** The server's own model identity: an agent without an owner. */
export const aiIdentity = sql`(${s.actor.kind} = 'agent' and ${s.actor.name} = ${systemName} and ${s.actor.ownerId} is null)`;

/** The agent identity under which server model jobs propose drafts and suggestions. */
export async function ensureAiActor(db: Db, audit: Audit) {
  const [existing] = await db.select().from(s.actor).where(aiIdentity).limit(1);
  if (existing) return existing;
  const [taken] = await db
    .select({ id: s.actor.id })
    .from(s.actor)
    .where(eq(s.actor.handle, systemHandle));
  const created = await audit.insert("actor", {
    handle: taken ? `${systemHandle}-${randomUUID()}` : systemHandle,
    name: systemName,
    kind: "agent",
  });
  await audit.flush("KI-Autor eingerichtet.");
  return created;
}
