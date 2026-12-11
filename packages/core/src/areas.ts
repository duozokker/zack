import { eq, isNull } from "drizzle-orm";
import {
  type Area,
  type AreaState,
  areaEntities,
  areaIds,
  defaultAreaIds,
  disabledAreaMessage,
  namespaceArea,
} from "./area-definitions.ts";
import type { ManifestEntry } from "./contract.ts";
import type { Db } from "./db/index.ts";
import { actor, timeEntry, workspaceArea } from "./db/schema.ts";
import { OpError } from "./errors.ts";

export function defaultAreas(value: string | undefined) {
  const requested = (value ?? defaultAreaIds.join(","))
    .split(",")
    .map((key) => key.trim());
  return areaIds.filter((area) => requested.includes(area));
}

export async function initializeAreas(
  db: Db,
  value = process.env.ZACK_DEFAULT_AREAS,
) {
  const enabled = defaultAreas(value);
  for (const area of areaIds) {
    await db
      .update(workspaceArea)
      .set({ enabled: enabled.includes(area) })
      .where(eq(workspaceArea.area, area));
  }
}

export async function readAreas(db: Db): Promise<AreaState> {
  const rows = await db
    .select({ area: workspaceArea.area, enabled: workspaceArea.enabled })
    .from(workspaceArea);
  const values = new Map(rows.map(({ area, enabled }) => [area, enabled]));
  return Object.fromEntries(
    areaIds.map((id) => [id, values.get(id) ?? true]),
  ) as AreaState;
}

export async function isAreaOn(db: Db, area: Area) {
  const [row] = await db
    .select({ enabled: workspaceArea.enabled })
    .from(workspaceArea)
    .where(eq(workspaceArea.area, area));
  return row?.enabled ?? true;
}

export function requireEnabled(areas: AreaState, area: Area) {
  if (!areas[area]) throw areaDisabled(area);
}

export class AreaDisabledError extends OpError {
  constructor(readonly area: Area) {
    super("area_disabled", disabledAreaMessage(area, "de"));
  }
}

export function areaDisabled(area: Area) {
  // German as before: the web names the area by matching this sentence
  // (apps/web/src/lib/errors.ts). Moving it to English needs a code per area.
  return new AreaDisabledError(area);
}

export function visibleManifest(
  manifest: readonly ManifestEntry[],
  areas: AreaState,
) {
  return manifest.filter(({ name }) => {
    const area = namespaceArea(name);
    return area === "core" || (area !== undefined && areas[area]);
  });
}

export function areaForEntity(entity: string) {
  return areaIds.find((area) =>
    (areaEntities[area] as readonly string[]).includes(entity),
  );
}

export async function assertAreaCanChange(
  db: Db,
  area: string,
  enabled: boolean,
) {
  if (area !== "time" || enabled) return;
  const running = await db
    .select({
      handle: actor.handle,
      id: timeEntry.id,
      startedAt: timeEntry.startedAt,
    })
    .from(timeEntry)
    .innerJoin(actor, eq(actor.id, timeEntry.actorId))
    .where(isNull(timeEntry.endedAt))
    .orderBy(actor.handle);
  if (!running.length) return;
  const timers = running.map(
    ({ handle, id, startedAt }) => `@${handle} (${startedAt}, ${id})`,
  );
  throw new OpError(
    "conflict",
    `Stoppe zuerst die laufenden Timer: ${timers.join(", ")}.`,
  );
}
