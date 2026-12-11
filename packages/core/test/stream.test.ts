import { eq } from "drizzle-orm";
import { expect, it, vi } from "vitest";
import { stream } from "../../../apps/web/src/server/http.server";
import { createTestDb } from "../src/db/testing.ts";
import { type Actor, callOp, EventBus, schema } from "../src/index.ts";

const runtime = vi.hoisted(() => ({ get: vi.fn(), session: vi.fn() }));
vi.mock("../../../apps/web/src/server/runtime.server", () => ({
  getRuntime: runtime.get,
}));
vi.mock("../../../apps/web/src/server/auth.server", () => ({
  sessionIdentity: runtime.session,
  getAuth: vi.fn(),
}));

it("closes streams at revalidation after token revocation, disablement, or session end", async () => {
  const { db, close } = await createTestDb();
  const bus = new EventBus();
  runtime.get.mockResolvedValue({ db, bus });
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });

  async function check(
    headers: HeadersInit,
    invalidate: () => Promise<unknown>,
    immediate = false,
  ) {
    const abort = new AbortController();
    const response = await stream(
      new Request("http://localhost:4310/api/v1/stream", {
        headers,
        signal: abort.signal,
      }),
    );
    expect(response.status).toBe(200);
    const reader = response.body?.getReader();
    if (!reader) throw new Error("Missing stream body");
    try {
      expect(new TextDecoder().decode((await reader.read()).value)).toBe(
        ": connected\n\n",
      );
      await vi.advanceTimersByTimeAsync(15_000);
      expect(new TextDecoder().decode((await reader.read()).value)).toBe(
        ": heartbeat\n\n",
      );
      await invalidate();
      if (!immediate) await vi.advanceTimersByTimeAsync(15_000);
      expect(await reader.read()).toMatchObject({ done: true });
    } finally {
      abort.abort();
    }
  }

  try {
    const [actor] = await db
      .insert(schema.actor)
      .values({
        handle: "stream-owner",
        name: "Owner",
        kind: "human",
        role: "owner",
      })
      .returning();
    const issueToken = (name: string) =>
      callOp({ db, actor, via: "api", now: new Date() }, "token.create", {
        name,
      });
    const first = await issueToken("First stream");
    await check({ authorization: `Bearer ${first.token}` }, async () => {
      await db
        .update(schema.apiToken)
        .set({ revokedAt: new Date().toISOString() })
        .where(eq(schema.apiToken.id, first.id));
    });
    const second = await issueToken("Second stream");
    await check({ authorization: `Bearer ${second.token}` }, async () => {
      await db
        .update(schema.actor)
        .set({ disabledAt: new Date().toISOString() })
        .where(eq(schema.actor.id, actor.id));
    });

    await db
      .update(schema.actor)
      .set({ disabledAt: null })
      .where(eq(schema.actor.id, actor.id));
    const third = await issueToken("Revoked stream");
    await check(
      { authorization: `Bearer ${third.token}` },
      () =>
        callOp(
          { db, actor, bus, via: "api", now: new Date() },
          "token.revoke",
          { id: third.id },
        ),
      true,
    );

    let session: Actor | null = actor;
    runtime.session.mockImplementation(async () =>
      session ? { actor: session } : null,
    );
    await check({}, async () => {
      session = null;
    });
    const checking = Promise.withResolvers<{ actor: Actor }>();
    runtime.session
      .mockResolvedValueOnce({ actor })
      .mockReturnValueOnce(checking.promise)
      .mockResolvedValue({ actor });
    const controller = new AbortController();
    const response = await stream(
      new Request("http://localhost:4310/api/v1/stream", {
        signal: controller.signal,
      }),
    );
    const reader = response.body?.getReader();
    if (!reader) throw new Error("Missing stream body");
    try {
      await reader.read();
      const access = {
        entity: "actor",
        id: actor.id,
        op: "person.remove",
        actorId: actor.id,
        accessChanged: true,
      };
      const write = {
        entity: "task",
        id: actor.id,
        op: "task.update",
        actorId: actor.id,
      };
      const events = [
        access,
        write,
        { ...access, op: "agent.delete" },
        { ...write, op: "task.status" },
      ];
      bus.publish(events);
      checking.resolve({ actor });
      for (const expected of events) {
        const { value } = await reader.read();
        expect(new TextDecoder().decode(value)).toBe(
          `data: ${JSON.stringify(expected)}\n\n`,
        );
      }
    } finally {
      controller.abort();
    }
  } finally {
    vi.useRealTimers();
    await close();
  }
}, 30_000);

it("streams pin events only to the person who pinned", async () => {
  const { db, close } = await createTestDb();
  const bus = new EventBus();
  runtime.get.mockResolvedValue({ db, bus });
  const [actor] = await db
    .insert(schema.actor)
    .values({ handle: "pin-reader", name: "Reader", kind: "human" })
    .returning();
  runtime.session.mockResolvedValue({ actor });
  const controller = new AbortController();
  try {
    const response = await stream(
      new Request("http://localhost:4310/api/v1/stream", {
        signal: controller.signal,
      }),
    );
    const reader = response.body?.getReader();
    if (!reader) throw new Error("Missing stream body");
    await reader.read();
    const pin = { entity: "doc_pin", id: actor.id, op: "doc.pin" };
    const own = { ...pin, actorId: actor.id };
    bus.publish([{ ...pin, actorId: "someone-else" }, own]);
    expect(new TextDecoder().decode((await reader.read()).value)).toBe(
      `data: ${JSON.stringify(own)}\n\n`,
    );
  } finally {
    controller.abort();
    await close();
  }
}, 30_000);
