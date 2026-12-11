import { and, eq, isNull, type SQLWrapper, sql } from "drizzle-orm";
import {
  type Area,
  type AreaState,
  namespaceArea,
} from "../area-definitions.ts";
import { areaForEntity, requireEnabled } from "../areas.ts";
import type { Db } from "./index.ts";
import * as s from "./schema.ts";

const runApproval = "run-task";
const ideaPrefix = "idea:";

export function referenceArea(value: unknown): Area | undefined {
  return typeof value === "string" && value.startsWith(ideaPrefix)
    ? "ideas"
    : undefined;
}

export function visibleReference(value: SQLWrapper) {
  return sql`left(coalesce(${value}, ''), ${ideaPrefix.length}) <> ${ideaPrefix}`;
}

export function requestArea(row: { approval?: unknown }): Area | undefined {
  const approval = row.approval as
    | { resource?: string; payload?: { kind?: string } }
    | undefined;
  if (approval?.resource === "key-review" || approval?.resource === "ssh")
    return "keys";
  return approval?.payload?.kind === runApproval ? "runner" : undefined;
}

export function visibleRequest(
  areas: AreaState,
  approval: SQLWrapper = s.request.approval,
) {
  return and(
    areas.runner
      ? undefined
      : sql`(${approval}->'payload'->>'kind') is distinct from ${runApproval}`,
    areas.keys
      ? undefined
      : sql`coalesce(${approval}->>'resource', '') not in ('key-review', 'ssh')`,
  );
}

export function suggestionAreas(row: s.Snapshot) {
  const input = row.input as s.Snapshot | undefined;
  const base = row.base as s.Snapshot | undefined;
  const operation = namespaceArea(String(row.op));
  return [
    operation === "core" ? undefined : (operation ?? "asse"),
    operation === "core" && (input?.assetId || base?.assetId)
      ? ("asse" as const)
      : undefined,
    referenceArea(input?.of),
    referenceArea(base?.of),
  ];
}

export function visibleSuggestionRecord(
  areas: AreaState,
  op: SQLWrapper,
  input: SQLWrapper,
  base: SQLWrapper,
) {
  return and(
    areas.asse
      ? undefined
      : sql`(
      ${op} is not distinct from 'routine.update'
      and ${input}->>'assetId' is null and ${base}->>'assetId' is null
    )`,
    areas.ideas
      ? undefined
      : and(
          visibleReference(sql`${input}->>'of'`),
          visibleReference(sql`${base}->>'of'`),
        ),
  );
}

export function visibleInboxRecord(
  areas: AreaState,
  field: (name: keyof typeof s.inboxItem.$inferSelect) => SQLWrapper,
) {
  const suggestion = s.portfolioSuggestion;
  const visibleSuggestion = visibleSuggestionRecord(
    areas,
    suggestion.op,
    suggestion.input,
    suggestion.base,
  );
  return and(
    areas.time
      ? undefined
      : and(
          isNull(field("timeWeekId")),
          sql`${field("kind")}::text not like 'time\_%'`,
        ),
    areas.ideas
      ? undefined
      : and(
          isNull(field("ideaId")),
          isNull(field("experimentId")),
          isNull(field("ideaCommentId")),
        ),
    visibleSuggestion
      ? sql`not exists (select 1 from ${suggestion}
        where ${suggestion.id} = (${field("portfolioSuggestionId")})::uuid
          and not (${visibleSuggestion}))`
      : undefined,
    areas.keys ? undefined : sql`${field("kind")}::text <> 'key_ended'`,
    areas.meetings ? undefined : isNull(field("meetingId")),
    areas.wiki ? undefined : sql`${field("kind")}::text <> 'doc_change'`,
    areas.runner && areas.keys
      ? undefined
      : sql`not exists (select 1 from ${s.request}
        where ${s.request.id} = (${field("requestId")})::uuid and not (${visibleRequest(areas)}))`,
  );
}

async function inboxAreas(db: Db, row: s.Snapshot) {
  const request =
    typeof row.requestId === "string"
      ? await db.query.request.findFirst({
          where: eq(s.request.id, row.requestId),
        })
      : undefined;
  const suggestion =
    typeof row.portfolioSuggestionId === "string"
      ? await db.query.portfolioSuggestion.findFirst({
          where: eq(s.portfolioSuggestion.id, row.portfolioSuggestionId),
        })
      : undefined;
  return [
    row.timeWeekId || String(row.kind).startsWith("time_")
      ? ("time" as const)
      : undefined,
    row.ideaId || row.experimentId || row.ideaCommentId
      ? ("ideas" as const)
      : undefined,
    row.kind === "key_ended" ? ("keys" as const) : undefined,
    row.kind === "doc_change" ? ("wiki" as const) : undefined,
    request && requestArea(request),
    ...(suggestion ? suggestionAreas(suggestion) : []),
  ];
}

async function recordAreas(db: Db, entity: string, row: s.Snapshot | null) {
  if (!row) return [];
  switch (entity) {
    case "inbox_item":
      return inboxAreas(db, row);
    case "request":
      return [requestArea(row)];
    case "portfolio_suggestion":
      return suggestionAreas(row);
    case "portfolio_link":
      return ["asse" as const, referenceArea(row.from), referenceArea(row.to)];
    case "win":
      return ["asse" as const, referenceArea(row.of)];
    default:
      return [areaForEntity(entity)];
  }
}

export async function recordIsVisible(
  db: Db,
  areas: AreaState,
  entity: string,
  row: s.Snapshot,
) {
  return (await recordAreas(db, entity, row)).every(
    (area) => !area || areas[area],
  );
}

export async function requireRecordChange(
  db: Db,
  areas: () => Promise<AreaState>,
  entity: string,
  before: s.Snapshot | null,
  after: s.Snapshot | null = before,
) {
  const affected = new Set([
    ...(await recordAreas(db, entity, before)),
    ...(after === before ? [] : await recordAreas(db, entity, after)),
  ]);
  if (
    entity === "task" &&
    ["ideaId", "experimentId"].some(
      (field) => (before?.[field] ?? null) !== (after?.[field] ?? null),
    )
  )
    affected.add("ideas");
  if (
    entity === "routine" &&
    (before?.assetId ?? null) !== (after?.assetId ?? null)
  )
    affected.add("asse");
  const runnerFields =
    entity === "task"
      ? ["runPreference", "uncertainRunId"]
      : entity === "actor"
        ? ["workerDelivery", "runDefault", "workspaceRunDefault"]
        : [];
  if (
    runnerFields.some(
      (field) =>
        JSON.stringify(before?.[field] ?? null) !==
        JSON.stringify(after?.[field] ?? null),
    )
  )
    affected.add("runner");
  for (const area of affected) if (area) requireEnabled(await areas(), area);
}

export function visibleRecordFields(
  areas: AreaState,
  entity: string,
  row: s.Snapshot | null,
) {
  if (!row) return null;
  if (entity === "routine" && !areas.asse && "assetId" in row)
    return { ...row, assetId: null };
  if (entity === "task")
    return {
      ...row,
      ...(!areas.ideas ? { ideaId: null, experimentId: null } : {}),
      ...(!areas.runner
        ? {
            runPreference: null,
            uncertainRunId: null,
            ...("agentDelivery" in row ? { agentDelivery: null } : {}),
          }
        : {}),
    };
  if (entity === "actor" && !areas.runner)
    return {
      ...row,
      workerDelivery: null,
      runDefault: null,
      workspaceRunDefault: null,
    };
  return row;
}
