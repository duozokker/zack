import type { OpOutput } from "@zack/core";
import { formatClock, formatDate, type Language, translator } from "@zack/i18n";
import type { Project } from "../tasks/model";

export type DocItem = OpOutput<"doc.list">[number];
export const newDocTitleKey = "webWiki.neueSeite";

export type DocDetail = OpOutput<"doc.get">;
export type DocVersion = OpOutput<"doc.history">[number];

export type TreeNode = DocItem & { children: TreeNode[] };
export type Section = {
  /** Project slug, or null for documents without a project. */
  project: string | null;
  label: string;
  nodes: TreeNode[];
};

/** Timestamps arrive as Postgres text (`2026-12-07 18:10:50.17+00`). */
export function parseTime(value: string) {
  return new Date(
    value.replace(" ", "T").replace(/([+-]\d\d)$/, "$1:00"),
  ).getTime();
}

/**
 * Documents grouped by project (documents without a project first), each
 * group a tree in server order. Children of archived or missing parents are
 * shown at the top level of their group, so nothing disappears.
 */
export function buildSections(
  docs: DocItem[],
  projects: Pick<Project, "slug" | "name">[],
  language: Language,
): Section[] {
  const byId = new Map(
    docs.map((doc) => [doc.id, { ...doc, children: [] as TreeNode[] }]),
  );
  const roots: TreeNode[] = [];
  for (const node of byId.values()) {
    const parent = node.parentId ? byId.get(node.parentId) : undefined;
    if (parent) parent.children.push(node);
    else roots.push(node);
  }
  const groups = new Map<string | null, TreeNode[]>();
  for (const node of roots)
    groups.set(node.project, [...(groups.get(node.project) ?? []), node]);
  const sections: Section[] = [];
  const general = groups.get(null);
  if (general)
    sections.push({
      project: null,
      label: translator(language)("webWiki.allgemein"),
      nodes: general,
    });
  for (const project of projects) {
    const nodes = groups.get(project.slug);
    if (nodes)
      sections.push({ project: project.slug, label: project.name, nodes });
  }
  for (const [slug, nodes] of groups)
    if (slug && !projects.some((p) => p.slug === slug))
      sections.push({ project: slug, label: slug, nodes });
  return sections;
}

export type VisibleRow = { node: TreeNode; depth: number; parent?: TreeNode };

/** Rows in display order, skipping children of collapsed documents. */
export function visibleRows(
  sections: Section[],
  collapsed: ReadonlySet<string>,
): VisibleRow[] {
  const rows: VisibleRow[] = [];
  const walk = (nodes: TreeNode[], depth: number, parent?: TreeNode) => {
    for (const node of nodes) {
      rows.push({ node, depth, parent });
      if (node.children.length && !collapsed.has(node.id))
        walk(node.children, depth + 1, node);
    }
  };
  for (const section of sections) walk(section.nodes, 0);
  return rows;
}

/** The document and every document below it, parents first. */
export function subtree(node: TreeNode): TreeNode[] {
  return [node, ...node.children.flatMap(subtree)];
}

export function findNode(
  sections: Section[],
  slug: string,
): TreeNode | undefined {
  const search = (nodes: TreeNode[]): TreeNode | undefined => {
    for (const node of nodes) {
      if (node.slug === slug) return node;
      const found = search(node.children);
      if (found) return found;
    }
  };
  for (const section of sections) {
    const found = search(section.nodes);
    if (found) return found;
  }
}

/** Ancestors of a document, outermost first. */
export function ancestors(docs: DocItem[], doc: Pick<DocItem, "parentId">) {
  const byId = new Map(docs.map((d) => [d.id, d]));
  const chain: DocItem[] = [];
  let parent = doc.parentId ? byId.get(doc.parentId) : undefined;
  while (parent && !chain.includes(parent)) {
    chain.unshift(parent);
    parent = parent.parentId ? byId.get(parent.parentId) : undefined;
  }
  return chain;
}

const umlauts: Record<string, string> = { ä: "ae", ö: "oe", ü: "ue", ß: "ss" };

/** A URL slug for a German title: `Release-Prozess für Q4` → `release-prozess-fuer-q4`. */
export function slugify(title: string) {
  return (
    title
      .toLowerCase()
      .replace(/[äöüß]/g, (char) => umlauts[char])
      .normalize("NFKD")
      .replace(/[\u0300-\u036f]/g, "")
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60)
      .replace(/-+$/, "") || "dokument"
  );
}

/** The slug, or the slug with the first free `-2`, `-3` … suffix. */
export function freeSlug(title: string, taken: ReadonlySet<string>) {
  const base = slugify(title);
  let slug = base;
  for (let n = 2; taken.has(slug); n++) slug = `${base}-${n}`;
  return slug;
}

/** Lowercase, umlauts spelled out, accents dropped: for matching titles. */
function fold(text: string) {
  return text
    .toLowerCase()
    .replace(/[äöüß]/g, (char) => umlauts[char])
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "");
}

/** Every word of the query starts a word of the title (`rel pro` finds "Release-Prozess"). */
export function matchesTitle(title: string, query: string) {
  const words = fold(title)
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
  const haystack = fold(title);
  return fold(query)
    .split(/\s+/)
    .filter(Boolean)
    .every(
      (part) =>
        words.some((word) => word.startsWith(part)) || haystack.includes(part),
    );
}

export type Heading = { level: number; text: string; index: number };

/** The headings of a document (levels 1–3), for "Auf dieser Seite". */
export function outline(doc: {
  content?: {
    type?: string;
    attrs?: Record<string, unknown>;
    content?: unknown[];
  }[];
}): Heading[] {
  const text = (node: unknown): string => {
    const n = node as { text?: string; content?: unknown[] };
    return n.text ?? (n.content ?? []).map(text).join("");
  };
  const headings: Heading[] = [];
  let index = 0;
  for (const node of doc.content ?? []) {
    if (node.type !== "heading") continue;
    const level = Number(node.attrs?.level ?? 1);
    if (level <= 3) headings.push({ level, text: text(node).trim(), index });
    index++;
  }
  return headings.filter((heading) => heading.text);
}

/**
 * Collapses runs of blank lines that the serializer leaves around tables,
 * outside fenced code. Keeps the stored Markdown tidy for agents.
 */
export function tidyMarkdown(markdown: string) {
  const lines = markdown.split("\n");
  const out: string[] = [];
  let fence: string | null = null;
  let blank = 0;
  for (const line of lines) {
    const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
    if (fence) {
      if (marker && marker[0] === fence[0] && marker.length >= fence.length)
        fence = null;
      out.push(line);
      continue;
    }
    if (marker) fence = marker;
    if (line.trim() === "") {
      blank++;
      if (blank > 1) continue;
    } else blank = 0;
    out.push(line);
  }
  while (out.length && out[0].trim() === "") out.shift();
  while (out.length && out.at(-1)?.trim() === "") out.pop();
  return out.join("\n");
}

const day = {
  day: "numeric",
  month: "long",
} as const;
const dayYear = {
  day: "numeric",
  month: "long",
  year: "numeric",
} as const;

/** `7. Dezember, 19:10` (with the year when it is not this year). */
export function editedAt(value: string, language: Language, now = new Date()) {
  const date = new Date(parseTime(value));
  const format = date.getFullYear() === now.getFullYear() ? day : dayYear;
  return `${formatDate(language, date, format)}, ${formatClock(language, date)}`;
}
