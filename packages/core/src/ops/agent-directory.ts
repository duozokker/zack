import {
  and,
  desc,
  eq,
  inArray,
  isNotNull,
  isNull,
  notInArray,
  or,
  sql,
} from "drizzle-orm";
import { readAreas } from "../areas.ts";
import { actor, apiToken, event, keyVersion, task } from "../db/schema.ts";
import { agentMachines } from "./agent-machines.ts";
import type { RunContext } from "./define.ts";
import { searchLike } from "./fields.ts";
import { historyAudience } from "./history-audience.ts";
import { isCollection, keyCatalog, keyRef } from "./key-bundles.ts";
import { mayListTokens } from "./people.ts";
import { requestTaskVisibility } from "./request-access.ts";

type Agent = typeof actor.$inferSelect;
const closed = ["done", "trash", "draft"] as const;
const iso = (value: string | null) =>
  value ? new Date(value).toISOString() : null;

/**
 * What another agent needs to know before it asks one: whose agent it is,
 * what it says it does, where and when it was last reachable, and what it
 * works on now. Rule I: no visibility logic of its own. Every section is
 * what the operation that lists that thing shows this caller (token.list,
 * connection.list, worker.list, task visibility), grouped by agent.
 */
export async function agentDetails(ctx: RunContext, agents: Agent[]) {
  const ids = agents.map((item) => item.id);
  if (!ids.length) return new Map<string, Record<string, unknown>>();
  const ownerIds = [
    ...new Set(agents.flatMap((item) => (item.ownerId ? [item.ownerId] : []))),
  ];
  const owners = ownerIds.length
    ? await ctx.db
        .select({ id: actor.id, handle: actor.handle, name: actor.name })
        .from(actor)
        .where(inArray(actor.id, ownerIds))
    : [];
  const listed = agents
    .filter((item) => mayListTokens(ctx, item))
    .map((item) => item.id);
  const tokens = listed.length
    ? await ctx.db
        .select({
          actorId: apiToken.actorId,
          lastUsedAt: sql<string | null>`max(${apiToken.lastUsedAt})`,
        })
        .from(apiToken)
        .where(
          and(inArray(apiToken.actorId, listed), isNull(apiToken.revokedAt)),
        )
        .groupBy(apiToken.actorId)
    : [];
  const machines = await agentMachines(ctx, ids);
  const tasks = await ctx.db
    .select({
      assignee: task.assigneeId,
      num: task.num,
      title: task.title,
      status: task.status,
    })
    .from(task)
    .where(
      and(
        inArray(task.assigneeId, ids),
        notInArray(task.status, [...closed]),
        requestTaskVisibility(ctx, task.id),
      ),
    )
    .orderBy(desc(task.updatedAt));
  return new Map(
    agents.map((item) => {
      const owner = owners.find((row) => row.id === item.ownerId);
      const own = machines.filter((row) => row.agentId === item.id);
      const seen = [
        tokens.find((row) => row.actorId === item.id)?.lastUsedAt ?? null,
        ...own.map((row) => row.lastSeen),
      ]
        .filter((value): value is string => !!value)
        .map((value) => iso(value) as string)
        .sort()
        .at(-1);
      return [
        item.id,
        {
          owner: owner ? { handle: owner.handle, name: owner.name } : null,
          description: item.capabilityProfile?.description || null,
          tags: item.capabilityProfile?.tags ?? [],
          reachable: {
            lastSeen: seen ?? null,
            machines: own.map(({ machine, harness, via, live, lastSeen }) => ({
              machine,
              harness,
              via,
              live,
              lastSeen: iso(lastSeen),
            })),
          },
          working: tasks
            .filter((row) => row.assignee === item.id)
            .slice(0, 5)
            .map((row) => ({
              task: `Z-${row.num}`,
              title: row.title,
              status: row.status,
            })),
        },
      ];
    }),
  );
}

/**
 * "Who has this": who holds a task (assigned, or wrote its history) or
 * stored a key, and agents whose profile or open tasks match the words.
 * Each comes with the reasons it matched. Rule I: tasks through task
 * visibility, history and key stores through history.list's audience.
 */
export async function whoHas(ctx: RunContext, query: string) {
  const reasons = new Map<string, string[]>();
  const add = (id: string | null, reason: string) => {
    if (!id) return;
    const list = reasons.get(id) ?? [];
    if (!list.includes(reason)) list.push(reason);
    reasons.set(id, list);
  };
  const history = historyAudience(ctx, await readAreas(ctx.db));
  const num = /^(?:Z-)?(\d{1,9})$/i.exec(query)?.[1];
  if (num) {
    const [row] = await ctx.db
      .select()
      .from(task)
      .where(
        and(eq(task.num, Number(num)), requestTaskVisibility(ctx, task.id)),
      );
    if (row) {
      add(row.assigneeId, `assigned Z-${row.num}`);
      const writers = await ctx.db
        .selectDistinct({ id: event.actorId })
        .from(event)
        .where(
          and(
            or(
              and(eq(event.entity, "task"), eq(event.entityId, row.id)),
              sql`${event.after}->>'taskId' = ${row.id}`,
            ),
            isNotNull(event.actorId),
            history,
          ),
        );
      for (const writer of writers)
        add(writer.id, `worked on Z-${row.num} (history)`);
    }
  }
  const key = /^(?:([\w.-]+)\/)?([A-Z][A-Z0-9_]{1,127})$/.exec(query);
  if (key) {
    const [, collection, name] = key;
    // key.get's catalogue and its collection matcher (`personal` is yours).
    const bundles = (await keyCatalog(ctx)).filter(
      (bundle) => !collection || isCollection(bundle, collection),
    );
    const ref = (id: string) =>
      keyRef(bundles.find((bundle) => bundle.id === id) as never, name);
    if (bundles.length) {
      const stores = await ctx.db
        .selectDistinct({ id: event.actorId, bundleId: keyVersion.bundleId })
        .from(keyVersion)
        .innerJoin(
          event,
          and(
            eq(event.at, keyVersion.createdAt),
            sql`${event.changes} @> jsonb_build_array(jsonb_build_object('id', ${keyVersion.id}::text))`,
          ),
        )
        .where(
          and(
            inArray(
              keyVersion.bundleId,
              bundles.map((bundle) => bundle.id),
            ),
            eq(keyVersion.name, name),
            history,
          ),
        );
      for (const store of stores)
        add(store.id, `stored ${ref(store.bundleId)}`);
    }
  }
  if (!num && !key) {
    const profiles = await ctx.db
      .select({ id: actor.id })
      .from(actor)
      .where(
        and(
          eq(actor.kind, "agent"),
          or(
            searchLike(sql`${actor.capabilityProfile}->>'description'`, query),
            searchLike(sql`${actor.capabilityProfile}->>'tags'`, query),
          ),
        ),
      );
    for (const row of profiles) add(row.id, "profile");
    const tasks = await ctx.db
      .select({ id: task.assigneeId, num: task.num })
      .from(task)
      .where(
        and(
          isNotNull(task.assigneeId),
          notInArray(task.status, [...closed]),
          requestTaskVisibility(ctx, task.id),
          or(
            searchLike(task.title, query),
            searchLike(
              sql`concat_ws(' ', ${task.stand}->>'goal', ${task.stand}->>'done', ${task.stand}->>'next', ${task.stand}->>'where')`,
              query,
            ),
          ),
        ),
      )
      .limit(20);
    for (const row of tasks) add(row.id, `works on Z-${row.num}`);
  }
  return reasons;
}
