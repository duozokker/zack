import { desc, eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";

const start = new Date("2026-12-08T09:00:00Z");
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let colleague: Actor;
let helper: Actor;
let builder: Actor;
let stranger: Actor;
const context = (actor = owner, now = start): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now,
  tz: "Europe/Berlin",
});
const days = (count: number) => new Date(start.getTime() + count * 86_400_000);
const agent = async (handle: string, by: Actor) => {
  await callOp(context(by), "agent.create", { handle });
  const [row] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, handle));
  return row;
};
const inbox = async (actor = owner) => callOp(context(actor), "inbox.list", {});

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Owner", email: "owner@example.test" },
      { id: "colleague", name: "Colleague", email: "colleague@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  colleague = await provisionActor(database.db, second);
  helper = await agent("helper", owner);
  builder = await agent("builder", owner);
  stranger = await agent("stranger", colleague);
  await callOp(context(), "project.create", { name: "Notes", tier: "firma" });
}, 30_000);
afterAll(async () => {
  await database?.close();
});

describe("blockers and records", () => {
  it("makes an agent's note for its own work a record and everything else a blocker", async () => {
    const own = await callOp(context(helper), "task.create", {
      title: "Check the export after the import",
      project: "notes",
    });
    const sibling = await callOp(context(helper), "task.create", {
      title: "Rebuild the search index",
      assignee: builder.handle,
    });
    const forPerson = await callOp(context(helper), "task.create", {
      title: "Decide on the invoice layout",
      assignee: owner.handle,
    });
    const forStranger = await callOp(context(helper), "task.create", {
      title: "Review the migration plan",
      assignee: stranger.handle,
    });
    const forBoard = await callOp(context(helper), "task.create", {
      title: "Update the onboarding page",
      assignee: null,
    });
    for (const task of [own, sibling, forPerson, forStranger, forBoard])
      expect(task.status).toBe("draft");
    expect(Date.parse(own.expiresAt ?? "")).toBe(+days(7));

    const items = await inbox();
    const role = (num: number) => items.find((item) => item.task === num)?.role;
    expect(role(own.num)).toBe("record");
    expect(role(sibling.num)).toBe("record");
    // A draft the owner's own agent proposes to the owner or the board is
    // noted for the owner: it waits for nobody (inbox-cards.ts ownAgentDraft)...
    expect(role(forPerson.num)).toBe("record");
    expect(role(forBoard.num)).toBe("record");
    // ...unless the owner set autonomy to approve every task first: then
    // every draft of their agents waits, the agent's own notes too.
    const preset = owner.autonomyPreset;
    await database.db
      .update(schema.actor)
      .set({ autonomyPreset: "approval" })
      .where(eq(schema.actor.id, owner.id));
    const strict = await inbox();
    const strictRole = (num: number) =>
      strict.find((item) => item.task === num)?.role;
    expect(strictRole(own.num)).toBe("blocker");
    expect(strictRole(forPerson.num)).toBe("blocker");
    expect(strictRole(forBoard.num)).toBe("blocker");
    await database.db
      .update(schema.actor)
      .set({ autonomyPreset: preset })
      .where(eq(schema.actor.id, owner.id));
    // Another person's agent: that person decides, in their own pile.
    expect(
      (await inbox(colleague)).find((item) => item.task === forStranger.num)
        ?.role,
    ).toBe("blocker");

    // Records never count as waiting.
    const { inbox: counts } = await callOp(context(), "prime", {});
    expect(counts.draft ?? 0).toBe(0);
    const cards = await callOp(context(), "task.list", { status: "draft" });
    expect(cards.find((card) => card.num === own.num)?.record).toBe(true);
    expect(cards.find((card) => card.num === forPerson.num)?.record).toBe(
      false,
    );
  });

  it("lets the agent close its own record with proof and keeps it marked as never confirmed", async () => {
    const note = await callOp(context(helper), "task.create", {
      title: "Clear the stale preview builds",
    });
    await expect(
      callOp(context(helper), "task.status", { id: note.num, status: "done" }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(context(helper), "task.status", { id: note.num, status: "doing" }),
    ).rejects.toMatchObject({ code: "conflict" });
    await expect(
      callOp(context(builder), "task.status", {
        id: note.num,
        status: "done",
        note: "Done.",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    await expect(
      callOp(context(helper), "task.status", {
        id: note.num,
        status: "done",
        note: "Removed 14 builds; the preview list is empty.",
      }),
    ).resolves.toMatchObject({
      status: "done",
      unconfirmed: true,
      approvedBy: null,
    });
    expect((await inbox()).some((item) => item.task === note.num)).toBe(false);

    // A draft that asks a person for their time stays theirs to decide.
    const ask = await callOp(context(helper), "task.create", {
      title: "Sign the supplier contract",
      assignee: owner.handle,
    });
    await expect(
      callOp(context(helper), "task.status", {
        id: ask.num,
        status: "done",
        note: "Signed.",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    await expect(
      callOp(context(), "task.status", { id: ask.num, status: "done" }),
    ).resolves.toMatchObject({
      status: "done",
      unconfirmed: false,
      approvedBy: owner.id,
    });
  });

  it("expires an abandoned record after a week and keeps blockers for two", async () => {
    const record = await callOp(context(helper), "task.create", {
      title: "Compare the two cache settings",
    });
    const blocker = await callOp(context(helper), "task.create", {
      title: "Approve the new cache setting",
      assignee: owner.handle,
    });
    await callOp(context(owner, days(8)), "sweep", {});
    await expect(
      callOp(context(), "task.get", { id: record.num }),
    ).resolves.toMatchObject({ status: "trash" });
    await expect(
      callOp(context(), "task.get", { id: blocker.num }),
    ).resolves.toMatchObject({ status: "draft" });
  });

  it("lists blockers from people before those from agents", async () => {
    const fromAgent = await callOp(context(stranger), "task.create", {
      title: "Pick a date for the review",
      assignee: owner.handle,
    });
    const fromPerson = await callOp(
      context(colleague, days(-1)),
      "task.create",
      {
        title: "Look at the offer draft",
        assignee: owner.handle,
      },
    );
    const order = (await inbox())
      .filter((item) => item.role === "blocker")
      .map((item) => item.task);
    expect(order.indexOf(fromPerson.num)).toBeLessThan(
      order.indexOf(fromAgent.num),
    );
  });
});

describe("one decision for blocker or record", () => {
  it("lets only a person move a draft across the line and moves the expiry with it", async () => {
    const board = await callOp(context(helper), "task.create", {
      title: "Draft from the shared board",
      assignee: null,
    });
    await expect(
      callOp(context(helper), "task.assign", {
        id: board.num,
        assignee: helper.handle,
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
    const note = await callOp(context(helper), "task.create", {
      title: "Own note to hand on",
    });
    await expect(
      callOp(context(helper), "task.assign", {
        id: note.num,
        assignee: owner.handle,
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
    // A person may, and the record's expiry follows the role.
    await expect(
      callOp(context(), "task.assign", {
        id: note.num,
        assignee: owner.handle,
      }),
    ).resolves.toMatchObject({ status: "draft", expiresAt: null });
    const kept = await callOp(context(), "task.assign", {
      id: board.num,
      assignee: helper.handle,
    });
    expect(Date.parse(kept.expiresAt ?? "")).toBe(+days(7));
    // Within the same side of the line an agent may still reassign.
    await callOp(context(helper), "task.stand", {
      id: board.num,
      goal: "Tidy the board draft",
      done: "Nothing yet",
      next: "Builder takes it",
      where: "This task",
      open: "None",
    });
    await expect(
      callOp(context(helper), "task.assign", {
        id: board.num,
        assignee: builder.handle,
      }),
    ).resolves.toMatchObject({ assigneeId: builder.id });
  });

  it("returns blockers before records when the list is cut", async () => {
    const waiting = await callOp(context(helper, days(-2)), "task.create", {
      title: "Old request for a person",
      assignee: owner.handle,
    });
    await callOp(context(helper), "task.create", {
      title: "Fresh note of my own",
    });
    const [first] = await callOp(context(), "inbox.list", { limit: 1 });
    expect(first).toMatchObject({ role: "blocker" });
    expect(first.task).not.toBeUndefined();
    expect(waiting.status).toBe("draft");
  });

  it("counts a mention on a record task as waiting in prime", async () => {
    const note = await callOp(context(helper), "task.create", {
      title: "Note with a question in it",
    });
    const before = (await callOp(context(), "prime", {})).inbox;
    await callOp(context(helper), "comment.add", {
      id: note.num,
      text: `@${owner.handle} can you check the server key?`,
    });
    const after = (await callOp(context(), "prime", {})).inbox;
    expect(after.mention ?? 0).toBe((before.mention ?? 0) + 1);
    expect(after.draft ?? 0).toBe(before.draft ?? 0);
  });

  it("lets an agent's confirmed commit only its own circle", async () => {
    const mine = await callOp(context(helper), "task.create", {
      title: "Pay the hosting bill as asked",
      assignee: owner.handle,
      confirmed: true,
    });
    expect(mine.status).toBe("todo");
    const sibling = await callOp(context(helper), "task.create", {
      title: "Rebuild the docs index as asked",
      assignee: builder.handle,
      confirmed: true,
    });
    expect(sibling.status).toBe("todo");
    const forColleague = await callOp(context(helper), "task.create", {
      title: "Review the offer for the trade fair",
      assignee: colleague.handle,
      confirmed: true,
    });
    expect(forColleague).toMatchObject({
      status: "draft",
      hint: expect.stringContaining("confirmed counts only"),
    });
    expect(
      (await inbox(colleague)).find((item) => item.task === forColleague.num),
    ).toMatchObject({ kind: "draft", role: "blocker" });
    await expect(
      callOp(context(colleague), "task.approve", { id: forColleague.num }),
    ).resolves.toMatchObject({ status: "todo", assigneeId: colleague.id });
    const forBoard = await callOp(context(helper), "task.create", {
      title: "Tidy the shared drive",
      assignee: null,
      confirmed: true,
    });
    expect(forBoard.status).toBe("draft");

    // A stricter person ("approval") gets waiting drafts even for confirmed
    // own-circle tasks (including self and sibling agents), bundled as a burst,
    // with a stable code, and the agent cannot close them itself.
    const strictBot = await agent("strict-bot", owner);
    // First prove default preset ("safe") keeps main behavior: confirmed own-circle opens, unconfirmed is a record.
    const safeConfirmed = await callOp(context(strictBot), "task.create", {
      title: "Safe preset confirmed task for self",
      assignee: strictBot.handle,
      confirmed: true,
    });
    expect(safeConfirmed.status).toBe("todo");
    const safeOwn = await callOp(context(strictBot), "task.create", {
      title: "Safe preset own note",
      assignee: strictBot.handle,
    });
    expect(safeOwn.status).toBe("draft");
    expect(
      (await inbox()).find((item) => item.task === safeOwn.num)?.role,
    ).toBe("record");
    await callOp(context(strictBot), "task.status", {
      id: safeOwn.num,
      status: "done",
      note: "Closed under safe preset.",
    });

    await callOp(context(owner), "agent.autonomy", { preset: "approval" });
    try {
      const strictOwner = await callOp(context(strictBot), "task.create", {
        title: "Book the train ticket as asked",
        assignee: owner.handle,
        confirmed: true,
      });
      const strictSelf = await callOp(context(strictBot), "task.create", {
        title: "Prepare invoice export for myself",
        assignee: strictBot.handle,
        confirmed: true,
      });
      const strictSibling = await callOp(context(strictBot), "task.create", {
        title: "Run nightly check on builder",
        assignee: builder.handle,
        confirmed: true,
      });
      for (const created of [strictOwner, strictSelf, strictSibling]) {
        expect(created).toMatchObject({
          status: "draft",
          expiresAt: null,
          code: "approval_required",
          hint: expect.stringContaining("autonomy setting requires approval"),
        });
      }
      const ownerInbox = await inbox();
      const rows = [strictOwner, strictSelf, strictSibling].map((t) =>
        ownerInbox.find((item) => item.task === t.num),
      );
      for (const row of rows) {
        expect(row).toMatchObject({ kind: "draft", role: "blocker" });
        expect(row?.card.startsWith("burst:")).toBe(true);
      }
      // All three from the same burst share one waiting card.
      expect(new Set(rows.map((r) => r?.card)).size).toBe(1);
      // The agent cannot close or discard its own approval-gated draft.
      await expect(
        callOp(context(strictBot), "task.status", {
          id: strictSelf.num,
          status: "done",
          note: "Tried to self-close.",
        }),
      ).rejects.toMatchObject({ code: "conflict" });
      await expect(
        callOp(context(strictBot), "task.status", {
          id: strictSibling.num,
          status: "trash",
        }),
      ).rejects.toMatchObject({ code: "conflict" });
      // Owner approves and the task opens.
      await expect(
        callOp(context(owner), "task.approve", { id: strictSelf.num }),
      ).resolves.toMatchObject({ status: "todo", assigneeId: strictBot.id });
    } finally {
      await callOp(context(owner), "agent.autonomy", { preset: "safe" });
    }
  });

  it("classifies a confirmed task asked for as a draft by the draft it becomes", async () => {
    const input = {
      title: "Sketch the archive layout for later",
      confirmed: true,
      status: "draft" as const,
    };
    const note = await callOp(context(helper), "task.create", input);
    expect(note.status).toBe("draft");
    // A draft for its own work is a record and expires like one.
    expect(Date.parse(note.expiresAt ?? "")).toBe(+days(7));
    expect((await inbox()).find((item) => item.task === note.num)?.role).toBe(
      "record",
    );
    // The duplicate lookup looks on the same side of the line.
    await expect(
      callOp(context(helper), "task.create", input),
    ).resolves.toMatchObject({ num: note.num, duplicate: true });
  });

  it("never answers a task for a person with the agent's own record", async () => {
    const note = await callOp(context(helper), "task.create", {
      title: "Check the invoice export",
      project: "notes",
    });
    const forPerson = await callOp(context(helper), "task.create", {
      title: "Check the invoice export",
      project: "notes",
      assignee: owner.handle,
    });
    expect(forPerson).not.toHaveProperty("duplicate");
    expect(forPerson.num).not.toBe(note.num);
    await expect(
      callOp(context(helper), "task.create", {
        title: "check the invoice export!",
        project: "notes",
        assignee: owner.handle,
      }),
    ).resolves.toMatchObject({ num: forPerson.num, duplicate: true });
  });

  it("sends an agent's blocker without a mention to its own person", async () => {
    const task = await callOp(context(helper), "task.create", {
      title: "Sync the price list",
      assignee: owner.handle,
      confirmed: true,
    });
    const result = await callOp(context(helper), "task.block", {
      id: task.num,
      text: "The shop credential fails with 401; I need a new one to continue.",
    });
    expect(result.mentions.notified).toEqual([owner.handle]);
    expect(await inbox()).toContainEqual(
      expect.objectContaining({ kind: "mention", task: task.num }),
    );
  });

  it("still reaches its person when the blocker mentions only another agent", async () => {
    const task = await callOp(context(helper), "task.create", {
      title: "Renew the staging certificate",
      assignee: owner.handle,
      confirmed: true,
    });
    const result = await callOp(context(helper), "task.block", {
      id: task.num,
      text: `@${builder.handle} the certificate request fails; the DNS record is missing.`,
    });
    expect(result.mentions.notified).toEqual([builder.handle, owner.handle]);
    expect(await inbox()).toContainEqual(
      expect.objectContaining({ kind: "mention", task: task.num }),
    );
  });

  it("never answers a task for another person's agent with that agent's own record", async () => {
    const theirs = await callOp(context(stranger), "task.create", {
      title: "Rotate the deploy keys",
    });
    const mine = await callOp(context(helper), "task.create", {
      title: "Rotate the deploy keys",
      assignee: stranger.handle,
    });
    expect(mine).not.toHaveProperty("duplicate");
    expect(mine.num).not.toBe(theirs.num);
    expect(
      (await inbox(colleague)).find((item) => item.task === mine.num)?.role,
    ).toBe("blocker");
  });

  it("lets an undo move a draft across the line only for a person", async () => {
    const note = await callOp(context(helper), "task.create", {
      title: "Tidy the release notes",
    });
    await callOp(context(owner), "task.assign", {
      id: note.num,
      assignee: owner.handle,
    });
    // An assignment an agent made before the rule existed, when records
    // had no expiry yet.
    const [event] = await database.db
      .select()
      .from(schema.event)
      .where(eq(schema.event.op, "task.assign"))
      .orderBy(desc(schema.event.at))
      .limit(1);
    await database.db
      .update(schema.event)
      .set({
        actorId: helper.id,
        changes: event.changes.map((change) =>
          change.entity === "task" && change.before
            ? { ...change, before: { ...change.before, expiresAt: null } }
            : change,
        ),
      })
      .where(eq(schema.event.id, event.id));
    await expect(
      callOp(context(helper), "history.revert", { id: event.id }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(context(owner, days(1)), "history.revert", { id: event.id });
    const back = await callOp(context(), "task.get", { id: note.num });
    expect(back).toMatchObject({ status: "draft", assigneeId: helper.id });
    expect(Date.parse(back.expiresAt ?? "")).toBe(+days(8));
  });

  it("sweeps a record at its own deadline and a blocker after two weeks", async () => {
    const record = await callOp(context(helper), "task.create", {
      title: "Recheck the slow report query",
    });
    const blocker = await callOp(context(helper), "task.create", {
      title: "Approve the report change",
      assignee: owner.handle,
    });
    // An old record the migration gave a fresh week.
    await database.db
      .update(schema.task)
      .set({ expiresAt: days(20).toISOString() })
      .where(eq(schema.task.id, record.id));
    await callOp(context(owner, days(15)), "sweep", {});
    await expect(
      callOp(context(), "task.get", { id: record.num }),
    ).resolves.toMatchObject({ status: "draft" });
    await expect(
      callOp(context(), "task.get", { id: blocker.num }),
    ).resolves.toMatchObject({ status: "trash" });
  });

  it("moves a removed agent's record under the same rules as an assignment", async () => {
    const temp = await agent("temp", owner);
    const note = await callOp(context(temp), "task.create", {
      title: "Archive the old exports",
    });
    expect(note.expiresAt).not.toBeNull();
    await callOp(context(owner), "agent.delete", { handle: temp.handle });
    const moved = await callOp(context(), "task.get", { id: note.num });
    expect(moved).toMatchObject({
      status: "draft",
      assigneeId: null,
      expiresAt: null,
    });
    expect((await inbox()).find((item) => item.task === note.num)?.role).toBe(
      "blocker",
    );
  });
});

describe("writing for a person outside the session", () => {
  const texts = [
    "Warum: Du willst, dass jedes Gespräch von selbst in Zack landet. Dafür muss Slack bei Huddles Notizen und Transkript schreiben. Was fehlt: ein Schalter in der Slack-Verwaltung, etwa 2 Minuten. Du musst das nicht selbst tun: Weitergeben, deinen Agent wählen.",
    "Warum: Du willst Besprechungen ohne Mitschreiben in Zack haben. Dafür muss das Meeting-Tool nach jedem Termin das Transkript an Zack schicken. Was fehlt: ein Zugangsschlüssel aus den Einstellungen des Meeting-Tools, etwa 5 Minuten. Du musst das nicht selbst tun: Weitergeben, deinen Agent wählen.",
    "Warum: Die KI-Kosten liegen im Dezember schon bei 80 % des Budgets. Was fehlt: deine Wahl, wie es weitergeht.\n- A: Budget um 200 € erhöhen, alles läuft weiter.\n- B: Nachtläufe pausieren, spart etwa die Hälfte.\n- C: Auf das kleinere Modell wechseln, Antworten werden etwas knapper.\nOhne Antwort pausiere ich am Freitag die Nachtläufe.",
    "Warum: Die Umstellung der Rechnungsvorlagen ist zu zwei Dritteln fertig, ich gebe sie ab.\nErledigt: Beratung und Produkt sind umgestellt und geprüft.\nWas fehlt: die Vorlage für Wartungsverträge, etwa eine Stunde.\nWo: im Wiki unter Rechnungen, Abschnitt Vorlagen.\nNächster Schritt: die Wartungsvorlage umstellen und einmal als Test verschicken.",
  ];

  it("accepts the shape an agent needs to explain itself, as a task and as a comment", async () => {
    for (const [index, body] of texts.entries()) {
      const task = await callOp(context(helper), "task.create", {
        title: `Explained task ${index + 1}`,
        body,
        assignee: owner.handle,
      });
      expect(task.body).toBe(body);
      await expect(
        callOp(context(helper), "comment.add", { id: task.num, text: body }),
      ).resolves.toMatchObject({ body });
    }
  });

  it("creates a task that reads like a choice and adds a hint", async () => {
    for (const input of [
      { title: "Weg 1/2/3 für den Export?" },
      {
        title: "Wie machen wir den Export?",
        body: "Welchen Weg nehmen wir?\n- Weg 1: CSV\n- Weg 2: Excel\n- Weg 3: beides",
      },
    ])
      await expect(
        callOp(context(helper), "task.create", input),
      ).resolves.toMatchObject({
        status: "draft",
        hint: "If you need a person to choose, use request.ask linked to this task.",
      });
    const work = await callOp(context(helper), "task.create", {
      title: "Test option A or B under load",
    });
    expect(work).not.toHaveProperty("hint");
  });

  it("stops only dumps, at the same cap people have", async () => {
    await expect(
      callOp(context(helper), "task.create", {
        title: "Many sentences",
        body: "Eins. Zwei. Drei. Vier. Fünf. Sechs. Sieben.",
      }),
    ).resolves.toMatchObject({ status: "draft" });
    await expect(
      callOp(context(helper), "task.create", {
        title: "Dump",
        body: "x".repeat(801),
      }),
    ).rejects.toMatchObject({ message: expect.stringContaining("/800") });
  });
});
