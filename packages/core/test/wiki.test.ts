import { eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  invokeOpWithEvents,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";
import { wikiLinks } from "../src/wiki-links.ts";

const start = new Date("2026-12-08T09:00:00Z");
const origin = "https://zack.example.test";
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;

function context(actor = owner, minutes = 0): OpContext {
  return {
    db: database.db,
    actor,
    via: "api",
    now: new Date(start.getTime() + minutes * 60_000),
    origin,
  };
}
const create = (slug: string, extra: Record<string, unknown> = {}) =>
  callOp(context(), "doc.create", { slug, title: slug, ...extra });
const order = async (parent: string) => {
  const docs = await callOp(context(), "doc.list", { limit: 500 });
  const id = docs.find((doc) => doc.slug === parent)?.id;
  return docs.filter((doc) => doc.parentId === id).map((doc) => doc.slug);
};

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Owner", email: "owner@example.test" },
      { id: "member", name: "Member", email: "member@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  member = await provisionActor(database.db, second);
}, 30_000);
afterAll(async () => {
  await database?.close();
});

describe("wiki pins", () => {
  it("pins per person, in pin order, and an unpin can be undone", async () => {
    await create("pin-a");
    await create("pin-b");
    await callOp(context(owner, 1), "doc.pin", { slug: "pin-b" });
    await callOp(context(owner, 2), "doc.pin", { slug: "pin-a" });
    // Pinning twice keeps one pin.
    await callOp(context(owner, 3), "doc.pin", { slug: "pin-b" });

    // The owner's pin on the team's page for agents (fuer-agenten) comes
    // with the workspace and stays last.
    const pinned = await callOp(context(), "doc.list", { pinned: true });
    expect(pinned.map((doc) => doc.slug)).toEqual([
      "pin-b",
      "pin-a",
      "fuer-agenten",
    ]);
    expect(pinned[0].pinnedAt).toBeTruthy();
    expect(await callOp(context(member), "doc.list", { pinned: true })).toEqual(
      [],
    );
    expect(
      (await callOp(context(member), "doc.get", { slug: "pin-a" })).pinnedAt,
    ).toBeNull();
    expect(
      (await callOp(context(), "doc.get", { slug: "pin-a" })).pinnedAt,
    ).toBeTruthy();

    const unpin = await invokeOpWithEvents(context(), "doc.pin", {
      slug: "pin-b",
      pinned: false,
    });
    expect(unpin.data).toEqual({ slug: "pin-b", pinnedAt: null });
    expect(
      (await callOp(context(), "doc.list", { pinned: true })).map(
        (d) => d.slug,
      ),
    ).toEqual(["pin-a", "fuer-agenten"]);
    await callOp(context(), "history.revert", { id: unpin.events?.[0] ?? "" });
    expect(
      (await callOp(context(), "doc.list", { pinned: true })).map(
        (d) => d.slug,
      ),
    ).toEqual(["pin-b", "pin-a", "fuer-agenten"]);
  });

  it("keeps pin events to the person who pinned", async () => {
    await create("pin-private");
    const pin = await invokeOpWithEvents(context(owner, 4), "doc.pin", {
      slug: "pin-private",
    });
    const event = pin.events?.[0] ?? "";
    const pinEvents = async (actor: Actor) =>
      (await callOp(context(actor), "history.list", { entity: "doc_pin" })).map(
        (event) => event.id,
      );
    expect(await pinEvents(owner)).toContain(event);
    expect(await pinEvents(member)).not.toContain(event);
    await expect(
      callOp(context(member), "history.revert", { id: event }),
    ).rejects.toMatchObject({ code: "not_found" });
    expect(
      (await callOp(context(), "doc.get", { slug: "pin-private" })).pinnedAt,
    ).toBeTruthy();
  });

  it("removes pins with the page they point to", async () => {
    await create("pin-gone");
    await callOp(context(), "doc.pin", { slug: "pin-gone" });
    await callOp(context(member), "doc.pin", { slug: "pin-gone" });
    await callOp(context(), "doc.archive", { slug: "pin-gone" });
    const deleted = await callOp(context(), "doc.delete", { slug: "pin-gone" });
    expect(deleted.deleted).toContainEqual(
      expect.objectContaining({ kind: "doc_pin", count: 2 }),
    );
    expect(await database.db.select().from(schema.docPin)).not.toContainEqual(
      expect.objectContaining({ actorId: member.id }),
    );
  });
});

describe("wiki order", () => {
  it("places a page before or after a sibling and renumbers the siblings", async () => {
    await create("order-root");
    for (const slug of ["order-1", "order-2", "order-3"])
      await create(slug, { parent: "order-root" });
    const third = await callOp(context(), "doc.get", { slug: "order-3" });

    await callOp(context(owner, 5), "doc.move", {
      slug: "order-3",
      before: "order-1",
    });
    expect(await order("order-root")).toEqual([
      "order-3",
      "order-1",
      "order-2",
    ]);
    const moved = await callOp(context(), "doc.get", { slug: "order-3" });
    // Moving is not an edit: same text version, same base for an open editor.
    expect(moved.updatedAt).toBe(third.updatedAt);
    expect(
      await callOp(context(), "doc.history", { slug: "order-3" }),
    ).toHaveLength(1);

    await callOp(context(), "doc.move", { slug: "order-3", after: "order-2" });
    expect(await order("order-root")).toEqual([
      "order-1",
      "order-2",
      "order-3",
    ]);
  });

  it("appends a page moved into a new parent and undoes the move", async () => {
    await create("nest-root");
    await create("nest-a", { parent: "nest-root" });
    await create("nest-b", { parent: "nest-root" });
    await create("nest-loose");
    const move = await invokeOpWithEvents(context(), "doc.move", {
      slug: "nest-loose",
      parent: "nest-root",
    });
    expect(await order("nest-root")).toEqual([
      "nest-a",
      "nest-b",
      "nest-loose",
    ]);
    await callOp(context(), "history.revert", { id: move.events?.[0] ?? "" });
    expect(await order("nest-root")).toEqual(["nest-a", "nest-b"]);

    // Placing next to a page takes its parent; outdent = after the parent.
    await callOp(context(), "doc.move", { slug: "nest-b", after: "nest-root" });
    expect(
      (await callOp(context(), "doc.get", { slug: "nest-b" })).parentId,
    ).toBeNull();
    const undo = await invokeOpWithEvents(context(), "doc.move", {
      slug: "nest-a",
      before: "nest-loose",
    });
    expect(undo.events).toHaveLength(1);
  });

  it("moves a project page into a page that is in no project", async () => {
    const project = await callOp(context(), "project.create", {
      name: "Umzug",
      tier: "produkt",
    });
    await create("general-parent");
    await create("project-page", { project: project.slug });
    await callOp(context(), "doc.move", {
      slug: "project-page",
      parent: "general-parent",
    });
    expect(
      await callOp(context(), "doc.get", { slug: "project-page" }),
    ).toMatchObject({ project: null });
    expect(await order("general-parent")).toEqual(["project-page"]);
  });

  it("refuses contradictory placements", async () => {
    await create("bad-root");
    await create("bad-child", { parent: "bad-root" });
    await create("bad-other");
    for (const input of [
      { slug: "bad-other", before: "bad-child", after: "bad-child" },
      { slug: "bad-other", before: "bad-other" },
      { slug: "bad-other", before: "bad-child", sort: 3 },
      { slug: "bad-other", before: "bad-child", parent: null },
      { slug: "bad-root", before: "bad-child" },
    ])
      await expect(callOp(context(), "doc.move", input)).rejects.toMatchObject({
        code: "validation",
      });
  });
});

describe("wiki links", () => {
  it("lists the pages whose stored Markdown links to a page", async () => {
    await create("link-target", { title: "Ziel" });
    const page = (slug: string, title: string, bodyMd: string) =>
      callOp(context(), "doc.create", { slug, title, bodyMd });
    await page("link-inline", "B inline", "Siehe [Ziel](/wiki/link-target).");
    await page(
      "link-absolute",
      "A absolut",
      `Mehr: <${origin}/wiki/link-target#abschnitt>`,
    );
    await page(
      "link-reference",
      "C Referenz",
      "Das [Ziel][z].\n\n[z]: /wiki/link-target",
    );
    await page("link-prefix", "D Präfix", "[Anders](/wiki/link-target-two)");
    await page(
      "link-code",
      "E Code",
      "`[x](/wiki/link-target)`\n\n```md\n[x](/wiki/link-target)\n```",
    );
    await page(
      "link-elsewhere",
      "F Fremd",
      "[Ziel](https://other.example.test/wiki/link-target)",
    );
    await page("link-archived", "G Archiv", "[Ziel](/wiki/link-target)");
    await callOp(context(), "doc.archive", { slug: "link-archived" });

    const links = await callOp(context(), "doc.backlinks", {
      slug: "link-target",
    });
    expect(links.map((link) => link.slug)).toEqual([
      "link-absolute",
      "link-inline",
      "link-reference",
    ]);
    expect(links[0]).toEqual({
      slug: "link-absolute",
      title: "A absolut",
      project: null,
      updatedAt: expect.any(String),
    });
  });

  it("reads links from Markdown", () => {
    expect([
      ...wikiLinks(
        [
          '[a](/wiki/one) [b](</wiki/two> "Titel") <https://x.test/wiki/three>',
          "[c](https://x.test/wiki/four?x=1)",
          "~~~\n[d](/wiki/five)\n~~~",
          "``[e](/wiki/six)``",
          // Not links: an indented code block and an image.
          "    [g](/wiki/nine)",
          "![h](/wiki/ten)",
          // Shown as a link: a bare address and a nested list item.
          "Siehe https://x.test/wiki/seven dort.",
          "- Liste\n    - [f](/wiki/eight)",
        ].join("\n\n"),
        "https://x.test/",
      ),
    ]).toEqual(["one", "two", "three", "four", "seven", "eight"]);
  });
});

describe("wiki archive", () => {
  it("archives a page with its subpages and restores them together", async () => {
    await create("arch-root");
    await create("arch-page", { parent: "arch-root" });
    await create("arch-child", { parent: "arch-page" });
    await create("arch-earlier", { parent: "arch-page" });
    await callOp(context(owner, 1), "doc.archive", { slug: "arch-earlier" });
    await callOp(context(owner, 2), "doc.archive", {
      slug: "arch-page",
      children: true,
    });
    const visible = async () =>
      (await callOp(context(), "doc.list", { limit: 500 })).map((d) => d.slug);
    expect(await visible()).not.toContain("arch-child");

    await callOp(context(owner, 3), "doc.restore", { slug: "arch-page" });
    expect(await visible()).toEqual(
      expect.arrayContaining(["arch-page", "arch-child"]),
    );
    // Archived on its own earlier: stays archived.
    expect(await visible()).not.toContain("arch-earlier");
    expect(
      (await callOp(context(), "doc.get", { slug: "arch-page" })).parentId,
    ).toBe((await callOp(context(), "doc.get", { slug: "arch-root" })).id);
  });

  it("keeps a subpage archived on its own in the same millisecond apart", async () => {
    await create("same-page");
    await create("same-child", { parent: "same-page" });
    await callOp(context(owner, 1), "doc.archive", { slug: "same-child" });
    await callOp(context(owner, 1), "doc.archive", {
      slug: "same-page",
      children: true,
    });
    await callOp(context(owner, 2), "doc.restore", { slug: "same-page" });
    const archived = await callOp(context(), "doc.list", {
      limit: 500,
      archived: true,
    });
    expect(
      archived.find((doc) => doc.slug === "same-child")?.archivedAt,
    ).toBeTruthy();
  });

  it("restores to the top level when the parent is gone", async () => {
    await create("orphan-root");
    await create("orphan-page", { parent: "orphan-root" });
    await callOp(context(owner, 1), "doc.archive", { slug: "orphan-page" });
    await callOp(context(owner, 2), "doc.archive", { slug: "orphan-root" });
    const restored = await callOp(context(owner, 3), "doc.restore", {
      slug: "orphan-page",
    });
    expect(restored).toMatchObject({ parentId: null, archivedAt: null });
  });
});

describe("wiki versions and search", () => {
  it("reads one saved version", async () => {
    await callOp(context(), "doc.create", {
      slug: "version-doc",
      title: "Erste",
      bodyMd: "Alt",
    });
    await callOp(context(owner, 1), "doc.update", {
      slug: "version-doc",
      title: "Zweite",
      bodyMd: "Neu",
    });
    const [, first] = await callOp(context(), "doc.history", {
      slug: "version-doc",
    });
    expect(
      await callOp(context(), "doc.version", {
        slug: "version-doc",
        version: first.id,
      }),
    ).toMatchObject({ title: "Erste", bodyMd: "Alt", actor: owner.handle });
    const other = await callOp(context(), "doc.create", {
      slug: "version-other",
      title: "Andere",
    });
    const [otherVersion] = await callOp(context(), "doc.history", {
      slug: other.slug,
    });
    await expect(
      callOp(context(), "doc.version", {
        slug: "version-doc",
        version: otherVersion.id,
      }),
    ).rejects.toMatchObject({ code: "not_found" });
  });

  it("lists versions saved in the same millisecond newest first", async () => {
    await callOp(context(), "doc.create", { slug: "tie-doc", title: "Eins" });
    for (const title of ["Zwei", "Drei"])
      await callOp(context(owner, 5), "doc.update", { slug: "tie-doc", title });
    const history = await callOp(context(), "doc.history", { slug: "tie-doc" });
    expect(history.map((version) => version.title)).toEqual([
      "Drei",
      "Zwei",
      "Eins",
    ]);
    expect(history[0].at).toBe(
      (await callOp(context(), "doc.get", { slug: "tie-doc" })).updatedAt,
    );
  });

  it("shows where a page matched in its text", async () => {
    await callOp(context(), "doc.create", {
      slug: "snippet-doc",
      title: "Handbuch",
      bodyMd: `# Einleitung\n\n${"Fülltext ".repeat(30)}\n\n- Das **Rücklaufventil** prüfen\n`,
    });
    const { docs } = await callOp(context(), "search", {
      query: "rücklaufventil",
    });
    const hit = docs.find((doc) => doc.slug === "snippet-doc");
    expect(hit?.snippet).toContain("Das Rücklaufventil prüfen");
    expect(hit?.snippet).not.toMatch(/[*#]/);
    const { docs: byTitle } = await callOp(context(), "search", {
      query: "Handbuch",
    });
    expect(byTitle.find((doc) => doc.slug === "snippet-doc")?.snippet).toBe(
      null,
    );
  });
});

it("keeps the schema's pin table unique per person and page", async () => {
  const [doc] = await database.db
    .select()
    .from(schema.doc)
    .where(eq(schema.doc.slug, "pin-a"));
  await expect(
    database.db
      .insert(schema.docPin)
      .values({ docId: doc.id, actorId: owner.id }),
  ).rejects.toThrow();
});
