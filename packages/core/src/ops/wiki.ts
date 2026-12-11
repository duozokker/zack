import { and, asc, eq, ilike, isNull, ne } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { found } from "../errors.ts";
import { wikiLinks } from "../wiki-links.ts";
import { defineOp, type RunContext } from "./define.ts";
import { getDoc, recordId, slug } from "./fields.ts";

/**
 * Wiki operations beyond reading and writing a page (those live with the
 * other document operations in projects.ts): pinning, backlinks and reading
 * one saved version.
 */

function pinOf(ctx: RunContext, docId: string) {
  return ctx.db.query.docPin.findFirst({
    where: and(eq(s.docPin.docId, docId), eq(s.docPin.actorId, ctx.actor.id)),
  });
}

const docPin = defineOp({
  name: "doc.pin",
  mcp: "code-only",
  summary:
    "Pin a wiki document for yourself (shown under Angeheftet); pinned: false removes your pin.",
  kind: "write",
  positional: ["slug"],
  input: z.strictObject({
    slug,
    pinned: z.boolean().default(true).describe("false removes your pin."),
  }),
  async handler(ctx, { slug, pinned }) {
    const doc = await getDoc(ctx, slug);
    const pin = await pinOf(ctx, doc.id);
    if (!pinned) {
      if (pin) await ctx.audit.remove("doc_pin", pin);
      return { slug: doc.slug, pinnedAt: null };
    }
    const kept =
      pin ??
      (await ctx.audit.insert("doc_pin", {
        docId: doc.id,
        actorId: ctx.actor.id,
      }));
    return { slug: doc.slug, pinnedAt: kept.createdAt };
  },
});

const docBacklinks = defineOp({
  name: "doc.backlinks",
  mcp: "code-only",
  summary:
    "List the pages whose Markdown links to a wiki document (/wiki/<slug>).",
  kind: "read",
  positional: ["slug"],
  input: z.strictObject({ slug }),
  async handler(ctx, { slug }) {
    const doc = await getDoc(ctx, slug);
    const rows = await ctx.db
      .select({
        slug: s.doc.slug,
        title: s.doc.title,
        project: s.project.slug,
        updatedAt: s.doc.updatedAt,
        bodyMd: s.doc.bodyMd,
      })
      .from(s.doc)
      .leftJoin(s.project, eq(s.project.id, s.doc.projectId))
      .where(
        and(
          isNull(s.doc.archivedAt),
          ne(s.doc.id, doc.id),
          // Slugs hold only a-z, 0-9 and "-": nothing to escape for LIKE.
          ilike(s.doc.bodyMd, `%/wiki/${doc.slug}%`),
        ),
      )
      .orderBy(asc(s.doc.title), asc(s.doc.slug));
    return rows
      .filter((row) => wikiLinks(row.bodyMd, ctx.origin).has(doc.slug))
      .map(({ bodyMd: _bodyMd, ...row }) => row);
  },
});

const docVersion = defineOp({
  name: "doc.version",
  mcp: "code-only",
  summary: "Read one saved version of a wiki document (IDs from doc.history).",
  kind: "read",
  positional: ["slug", "version"],
  input: z.strictObject({
    slug,
    version: recordId.describe("Version ID from doc.history."),
  }),
  async handler(ctx, { slug, version }) {
    const doc = await getDoc(ctx, slug);
    const [row] = await ctx.db
      .select({
        id: s.docVersion.id,
        title: s.docVersion.title,
        bodyMd: s.docVersion.bodyMd,
        at: s.docVersion.at,
        actor: s.actor.handle,
      })
      .from(s.docVersion)
      .innerJoin(s.actor, eq(s.actor.id, s.docVersion.actorId))
      .where(and(eq(s.docVersion.docId, doc.id), eq(s.docVersion.id, version)));
    return found(row, "Document version");
  },
});

export const wikiOps = [docPin, docBacklinks, docVersion] as const;
