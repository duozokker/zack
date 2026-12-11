import { eq } from "drizzle-orm";
import type { Db } from "../db/index.ts";
import * as s from "../db/schema.ts";

/** The meeting rules (one row, created with the defaults on first read). */
export async function meetingSettings(db: Db) {
  const [row] = await db
    .select()
    .from(s.meetingSetting)
    .where(eq(s.meetingSetting.id, s.meetingSettingId));
  if (row) return row;
  const [created] = await db
    .insert(s.meetingSetting)
    .values({})
    .onConflictDoNothing()
    .returning();
  return (
    created ??
    (
      await db
        .select()
        .from(s.meetingSetting)
        .where(eq(s.meetingSetting.id, s.meetingSettingId))
    )[0]
  );
}
