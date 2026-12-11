import { and, notInArray, type SQL, sql } from "drizzle-orm";
import {
  type AreaState,
  areaEntities,
  areaIds,
  operationNamespaces,
} from "../area-definitions.ts";
import {
  visibleInboxRecord,
  visibleReference,
  visibleRequest,
  visibleSuggestionRecord,
} from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { eventVisible } from "../meetings/visibility.ts";
import type { OpContext } from "./define.ts";
import { visibleRequestEvent } from "./request-access.ts";

export function visibleAreaEvents(areas: AreaState) {
  const hidden = areaIds.filter((area) => !areas[area]);
  const entities = hidden.flatMap((area) => areaEntities[area]);
  const namespaces = hidden.flatMap((area) => operationNamespaces[area]);
  return and(
    entities.length
      ? notInArray(sql<string>`${s.event.entity}::text`, entities)
      : undefined,
    namespaces.length
      ? notInArray(sql<string>`split_part(${s.event.op}, '.', 1)`, namespaces)
      : undefined,
    ...[s.event.before, s.event.after].map((snapshot) => {
      const field = (key: string) => sql`${snapshot}->>${key}`;
      const when = (entity: string, predicate: ReturnType<typeof and>) =>
        predicate
          ? sql`(${s.event.entity} <> ${entity} or ${snapshot} is null or (${predicate}))`
          : undefined;
      return and(
        when("request", visibleRequest(areas, sql`${snapshot}->'approval'`)),
        when("inbox_item", visibleInboxRecord(areas, field)),
        when(
          "portfolio_suggestion",
          visibleSuggestionRecord(
            areas,
            field("op"),
            sql`${snapshot}->'input'`,
            sql`${snapshot}->'base'`,
          ),
        ),
        areas.ideas
          ? undefined
          : and(
              when(
                "portfolio_link",
                and(
                  visibleReference(field("from")),
                  visibleReference(field("to")),
                ),
              ),
              when("win", visibleReference(field("of"))),
            ),
      );
    }),
  );
}

export const visibleBallotEvent = sql`(
  ${s.event.entity} <> 'idea_round_vote'
  or exists (
    select 1 from ${s.ideaRound}
    where ${s.ideaRound.closedAt} is not null
      and ${s.ideaRound.id}::text = coalesce(${s.event.after}->>'roundId', ${s.event.before}->>'roundId')
  )
)`;
/** Pins are personal: only their owner sees or undoes their events. */
export const visiblePinEvent = (actorId: string) => sql`(
  ${s.event.entity} <> 'doc_pin' or ${s.event.actorId} = ${actorId}
)`;
/**
 * history.list's audience: the events this caller may read. Whoever lists
 * who did what (the agent directory too) goes through it.
 */
export function historyAudience(
  ctx: OpContext,
  areas: AreaState,
): SQL | undefined {
  return and(
    visibleBallotEvent,
    visibleAreaEvents(areas),
    visiblePinEvent(ctx.actor.id),
    visibleRequestEvent(ctx),
    eventVisible(ctx.actor.ownerId ?? ctx.actor.id),
    // Background AI (budget, models, notices with amounts) is the human
    // owner's: nobody else, not even the owner's agents, reads it.
    ctx.actor.kind === "human" && ctx.actor.role === "owner"
      ? undefined
      : sql`not (${s.event.entity} in ('workspace_setting', 'ai_tier') or ${s.event.op} like 'ai.%')`,
  );
}
