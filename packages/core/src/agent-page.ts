import { and, eq, inArray, isNull, or, sql } from "drizzle-orm";
import { systemAudit } from "./ai/notice.ts";
import type { Db } from "./db/index.ts";
import * as s from "./db/schema.ts";
import { forbidden, validation } from "./errors.ts";
import { recipientLanguage } from "./language.ts";
import { extractWikiLinks, textArrayOverlap } from "./ops/memory-core.ts";
import { discoverableDoc, memoryVisibility } from "./ops/memory-visibility.ts";

/**
 * "Für Agenten": the one wiki page in which a team tells every agent how it
 * works. Each agent's manual (prime) carries its Stand as the team's rules
 * and lists the pages it links to. It belongs to the workspace owner, is
 * pinned for them, and is created with the workspace or, for a workspace
 * that existed before, the next time the server starts. Its address stays
 * fixed so every agent finds it. People edit it like any page; an agent's
 * change becomes a suggestion a person accepts (memory's rule for every
 * published page), and no agent archives it.
 */
export const agentPageSlug = "fuer-agenten";

/** How much of the page the manual carries: the Stand's limit for agents. */
export const agentPageChars = 1800;

const seeds = {
  de: {
    title: "Für Agenten",
    standMd: `Wie wir in diesem Team mit Agenten arbeiten. Jeder Agent bekommt diesen Stand zu Beginn jeder Sitzung; ändern darf ihn jeder Mensch im Team.

- Kunden und Projekte heißen so wie in Zack; vor einem neuen Namen erst suchen.
- Zusagen an Kunden sind Entscheidungen: auf der Seite des Kunden mit Quelle festhalten.
- Was nur im Chat gesagt wurde, kommt in Zack, bevor die Sitzung endet.`,
    bodyMd: `Der Stand oben ist, was jeder Agent liest (bis 1.800 Zeichen). Seiten, die Agenten bei Bedarf lesen sollen, dort verlinken; Hintergrund und Beispiele gehören hierher.
`,
  },
  en: {
    title: "For agents",
    standMd: `How this team works with agents. Every agent gets this Stand at the start of each session; anyone in the team may change it.

- Customers and projects are called what Zack calls them; search before you add a new name.
- Promises to customers are decisions: record them on the customer's page with their source.
- What was only said in chat goes into Zack before the session ends.`,
    bodyMd: `The Stand above is what every agent reads (up to 1,800 characters). Link pages there that agents should read when relevant; background and examples belong here.
`,
  },
} as const;

/**
 * Creates the page when the workspace has an owner and no page at this
 * address (archived counts as present: the team turned it off). Call it
 * inside a write transaction, which holds the workspace's write lock.
 */
export async function ensureAgentPage(db: Db, at: Date) {
  const [present] = await db
    .select({ id: s.doc.id })
    .from(s.doc)
    .where(eq(s.doc.slug, agentPageSlug));
  if (present) return;
  const [owner] = await db
    .select({ id: s.actor.id })
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "human"),
        eq(s.actor.role, "owner"),
        isNull(s.actor.disabledAt),
        isNull(s.actor.removedAt),
      ),
    )
    .orderBy(s.actor.createdAt)
    .limit(1);
  if (!owner) return;
  const seed = seeds[await recipientLanguage(db)];
  const audit = systemAudit(db, at, "doc.create");
  const stamp = at.toISOString();
  const doc = await audit.insert("doc", {
    slug: agentPageSlug,
    title: seed.title,
    standMd: seed.standMd,
    bodyMd: seed.bodyMd,
    ownerId: owner.id,
    standUpdatedAt: stamp,
    standUpdatedBy: owner.id,
    verifiedAt: stamp,
    verifiedBy: owner.id,
    createdBy: owner.id,
    updatedBy: owner.id,
    updatedAt: stamp,
  });
  await audit.insert("doc_version", {
    docId: doc.id,
    title: doc.title,
    standMd: doc.standMd,
    bodyMd: doc.bodyMd,
    actorId: owner.id,
    at: stamp,
  });
  await audit.insert("doc_pin", { docId: doc.id, actorId: owner.id });
  await audit.flush(`Created ${seed.title}`, undefined, {
    entity: "doc",
    id: doc.id,
  });
}

export type AgentPage = {
  title: string;
  slug: string;
  /** The page's Stand, cut at `agentPageChars` characters and a line end. */
  text: string;
  /** More text follows on the page. */
  more: boolean;
  /** When and by whom the Stand last changed. */
  updatedAt: string;
  updatedBy: string;
  /** Published pages it links to, by title. */
  links: { title: string; slug: string }[];
};

/** The page as the manual shows it, or null when there is none or it is archived. */
export async function readAgentPage(
  db: Db,
  reader: { id: string },
): Promise<AgentPage | null> {
  const [page] = await db
    .select({
      id: s.doc.id,
      title: s.doc.title,
      slug: s.doc.slug,
      standMd: s.doc.standMd,
      updatedAt: sql<string>`coalesce(${s.doc.standUpdatedAt}, ${s.doc.updatedAt})`,
      archivedAt: s.doc.archivedAt,
      draft: s.doc.draft,
      updatedBy: s.actor.handle,
    })
    .from(s.doc)
    .innerJoin(
      s.actor,
      eq(
        s.actor.id,
        sql`coalesce(${s.doc.standUpdatedBy}, ${s.doc.updatedBy})`,
      ),
    )
    .where(eq(s.doc.slug, agentPageSlug));
  if (!page || page.archivedAt || page.draft) return null;
  // A line break written as CR is a line break (the manual quotes by line).
  const stand = (page.standMd ?? "").replace(/\r\n?/g, "\n").trim();
  let text = stand.slice(0, agentPageChars);
  if (text.length < stand.length) {
    const end = text.lastIndexOf("\n");
    if (end > agentPageChars / 2) text = text.slice(0, end);
  }
  // The reading list comes from the Stand alone, which only people approve;
  // the page's Verlauf takes agents' entries directly.
  const keys = extractWikiLinks([stand])
    .filter((link) => link.targetKind === "doc")
    .map((link) => link.rawTarget)
    .filter((key) => key !== agentPageSlug);
  const found = keys.length
    ? await db
        .select({
          title: s.doc.title,
          slug: s.doc.slug,
          aliases: s.doc.aliases,
        })
        .from(s.doc)
        .where(
          and(
            discoverableDoc(memoryVisibility(reader)),
            or(
              inArray(s.doc.slug, keys),
              textArrayOverlap(s.doc.aliases, keys),
            ),
          ),
        )
    : [];
  const links = keys.flatMap((key) => {
    const doc =
      found.find((row) => row.slug === key) ??
      found.find((row) => row.aliases.includes(key));
    return doc ? [{ title: doc.title, slug: doc.slug }] : [];
  });
  const unique = links.filter(
    (link, index) => links.findIndex((l) => l.slug === link.slug) === index,
  );
  return {
    title: page.title,
    slug: page.slug,
    text: text.trimEnd(),
    more: text.length < stand.length,
    updatedAt: new Date(page.updatedAt).toISOString(),
    updatedBy: page.updatedBy,
    links: unique,
  };
}

/**
 * Nobody moves the page off its address; no agent creates a page there,
 * gives any page its address or alias (not even its own draft), or archives
 * it. An agent's edit goes on as a suggestion.
 */
export function guardAgentPage(
  actor: { kind: string },
  doc: { slug?: string; aliases?: string[] | null },
  change:
    | { slug?: string | null; aliases?: string[] | null }
    | "create"
    | "archive" = {},
) {
  const norm = (name?: string | null) => name?.trim().toLowerCase();
  const aliases = (list?: string[] | null) => (list ?? []).map(norm);
  // The address is compared with the address alone: an alias a person gave
  // a draft never lets an agent make it the page's address.
  const claimed =
    change === "create"
      ? [norm(doc.slug), ...aliases(doc.aliases)]
      : typeof change === "object"
        ? [
            ...(norm(change.slug) !== norm(doc.slug)
              ? [norm(change.slug)]
              : []),
            ...aliases(change.aliases).filter(
              (name) =>
                name !== norm(doc.slug) && !aliases(doc.aliases).includes(name),
            ),
          ]
        : [];
  if (
    actor.kind === "agent" &&
    (claimed.includes(agentPageSlug) ||
      (change === "archive" && doc.slug === agentPageSlug))
  )
    forbidden(
      "Only people keep the team's rules for agents (fuer-agenten).",
      "Propose a change with doc.update; a person accepts it, or tell your person.",
    );
  if (doc.slug !== agentPageSlug) return;
  if (
    typeof change === "object" &&
    change.slug !== undefined &&
    change.slug !== agentPageSlug
  )
    validation(
      "This page keeps its address: every agent reads it as fuer-agenten.",
      "Change its title or text instead.",
    );
}
