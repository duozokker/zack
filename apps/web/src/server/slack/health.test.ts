import { EventBus, schema } from "@zack/core";
import { createTestDb, enableTestAreas } from "@zack/core/testing";
import { eq, sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it } from "vitest";
import { pruneSlackReceipts } from "./health";
import { runSlackJobs } from "./worker";

let database: Awaited<ReturnType<typeof createTestDb>>;
beforeAll(async () => {
  database = await createTestDb();
  await enableTestAreas(database.db);
}, 30_000);
afterAll(async () => database?.close());

it("expires and caps receipt history while preserving the newest status facts and all jobs", async () => {
  const { db } = database;
  const jobs = schema.slackJob;
  const state = (request: string, extra = {}) => ({
    slackReceipt: { request, workspace: "TRETENTION" },
    ...extra,
  });
  const now = new Date();
  const old = new Date(now.getTime() - 31 * 86400_000).toISOString();
  const yesterday = new Date(now.getTime() - 2 * 86400_000).toISOString();
  await db.insert(jobs).values([
    { id: "receipt:old-event", createdAt: yesterday, state: state("events") },
    {
      id: "receipt:stale-problem",
      createdAt: old,
      state: state("events", { slackProblem: { at: old } }),
    },
    {
      id: "receipt:latest-reply",
      createdAt: old,
      state: state("commands", { slackReplyAt: old }),
    },
    {
      id: "receipt:latest-command",
      createdAt: yesterday,
      state: state("commands"),
    },
    {
      id: "receipt:latest-problem",
      createdAt: old,
      state: {
        slackReceipt: { request: "events", workspace: "TQUIET" },
        slackProblem: { at: old },
      },
    },
    { id: "TRETENTION:completed-job", createdAt: old, state: state("events") },
  ]);
  await db.insert(jobs).values({
    id: "receipt:recent-problem",
    createdAt: now.toISOString(),
    state: state("events", { slackProblem: { at: now.toISOString() } }),
  });
  await pruneSlackReceipts(db);
  const recent = await db.select({ id: jobs.id }).from(jobs);
  expect(
    recent.some(
      ({ id }) => id === "receipt:old-event" || id === "receipt:stale-problem",
    ),
  ).toBe(false);

  await db.execute(sql`
    insert into ${jobs} (id, created_at, state)
    select 'receipt:routine-' || i, now() + i * interval '1 millisecond',
      '{"slackReceipt":{"request":"events","workspace":"TRETENTION"}}'::jsonb
    from generate_series(1, 2001) as i
    union all
    select 'receipt:problem-' || i, now() + i * interval '1 millisecond',
      jsonb_build_object('slackReceipt', '{"request":"events","workspace":"TRETENTION"}'::jsonb,
        'slackProblem', jsonb_build_object('at', (now() + i * interval '1 millisecond')::text))
    from generate_series(1, 1001) as i
  `);

  await pruneSlackReceipts(db);

  const ids = (await db.select({ id: jobs.id }).from(jobs)).map(
    (row) => row.id,
  );
  expect(ids.filter((id) => id.startsWith("receipt:routine-"))).toHaveLength(
    2000,
  );
  expect(ids.filter((id) => id.startsWith("receipt:problem-"))).toHaveLength(
    1000,
  );
  expect(ids).toEqual(
    expect.arrayContaining([
      "receipt:latest-reply",
      "receipt:latest-command",
      "receipt:latest-problem",
      "receipt:routine-2001",
      "receipt:problem-1001",
      "TRETENTION:completed-job",
    ]),
  );
  for (const id of [
    "receipt:old-event",
    "receipt:stale-problem",
    "receipt:routine-1",
    "receipt:problem-1",
  ])
    expect(ids.includes(id), id).toBe(false);
});

it("leaves a due receipt untouched while claiming a real due job", async () => {
  const { db } = database;
  const jobs = schema.slackJob;
  const availableAt = "2026-01-01T00:00:00Z";
  const [receipt] = await db
    .insert(jobs)
    .values({
      id: "receipt:due",
      availableAt,
      state: { slackReceipt: { request: "events", workspace: "TRETENTION" } },
    })
    .returning();
  const id = "TRETENTION:due-job";
  await db.insert(jobs).values({ id, availableAt, payload: { kind: "test" } });
  await runSlackJobs(
    { db, bus: new EventBus() },
    {
      signingSecret: "test-signing-key",
      token: "test-token",
      baseUrl: "http://127.0.0.1:1/api",
      appUrl: "http://localhost",
      teamId: "TRETENTION",
      appId: undefined,
    },
  );
  expect(await db.select().from(jobs).where(eq(jobs.id, receipt.id))).toEqual([
    receipt,
  ]);
  expect(await db.select().from(jobs).where(eq(jobs.id, id))).toMatchObject([
    { attempts: 1, payload: null },
  ]);
});
