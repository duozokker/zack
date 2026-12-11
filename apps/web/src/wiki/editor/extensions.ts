import {
  type AnyExtension,
  getSchema,
  InputRule,
  type JSONContent,
} from "@tiptap/core";
import CodeBlock from "@tiptap/extension-code-block";
import HardBreak from "@tiptap/extension-hard-break";
import Highlight from "@tiptap/extension-highlight";
import Link from "@tiptap/extension-link";
import { TaskItem, TaskList } from "@tiptap/extension-list";
import { Table, TableKit } from "@tiptap/extension-table";
import { Markdown, MarkdownManager } from "@tiptap/markdown";
import type { Schema } from "@tiptap/pm/model";
import { Plugin, TextSelection } from "@tiptap/pm/state";
import StarterKit from "@tiptap/starter-kit";
import { type Language, translator } from "@zack/i18n";
import { tidyMarkdown } from "../model";
import { escapeText } from "./escape";
import {
  allowedHref,
  Callout,
  RawBlock,
  RawInline,
  RawMarkdown,
  WikiDetails,
  WikiDetailsContent,
  WikiDetailsSummary,
  WikiImage,
} from "./nodes";

/** Info strings of the two fenced blocks that render instead of showing code. */
export const MERMAID = "mermaid";
export const ARTIFACT = "html artifact";

export type BlockKind = "mermaid" | "artifact" | "code";
export function blockKind(language: unknown): BlockKind {
  const info =
    typeof language === "string" ? language.trim().toLowerCase() : "";
  if (info === MERMAID) return "mermaid";
  if (/^html\s+artifact$/.test(info)) return "artifact";
  return "code";
}

/** A fence longer than any backtick run in the code, so code may contain ``` itself. */
export function fenceFor(code: string) {
  const longest = Math.max(
    0,
    ...Array.from(code.matchAll(/`+/g), (match) => match[0].length),
  );
  return "`".repeat(Math.max(3, longest + 1));
}

/** Code blocks; Mermaid and HTML artifacts are code blocks with an info string. */
export const WikiCodeBlock = CodeBlock.extend({
  addAttributes() {
    return {
      language: {
        default: null,
        parseHTML: (element) =>
          element.getAttribute("data-language") ||
          element.firstElementChild?.className.match(/language-(\S+)/)?.[1] ||
          null,
        renderHTML: (attributes) =>
          attributes.language
            ? {
                "data-language": attributes.language,
                class: `language-${attributes.language}`,
              }
            : {},
      },
    };
  },
  parseMarkdown: (token, helpers) =>
    helpers.createNode(
      "codeBlock",
      { language: token.lang ? String(token.lang).trim() || null : null },
      token.text ? [helpers.createTextNode(String(token.text))] : [],
    ),
  renderMarkdown(node: JSONContent, h) {
    const code = node.content ? h.renderChildren(node.content) : "";
    const fence = fenceFor(code);
    return `${fence}${node.attrs?.language ?? ""}\n${code}\n${fence}`;
  },
  addProseMirrorPlugins() {
    const name = this.name;
    return [
      ...(this.parent?.() ?? []),
      // A closing ``` typed on the last line of a diagram or artifact ends
      // the block, as in Markdown, instead of becoming part of it.
      new Plugin({
        props: {
          handleTextInput(view, from, to, text) {
            const { $from } = view.state.selection;
            const block = $from.parent;
            if (text !== "`" || from !== to || block.type.name !== name)
              return false;
            if (blockKind(block.attrs.language) === "code") return false;
            const code = block.textContent;
            const offset = $from.parentOffset;
            const lineStart = code.lastIndexOf("\n", offset - 1) + 1;
            if (code.slice(lineStart, offset) !== "``") return false;
            if (code.slice(offset).trim()) return false;
            const start = $from.start();
            const tr = view.state.tr.delete(
              start + Math.max(0, lineStart - 1),
              start + code.length,
            );
            const after = tr.mapping.map($from.after());
            tr.insert(after, view.state.schema.nodes.paragraph.create());
            tr.setSelection(TextSelection.create(tr.doc, after + 1));
            view.dispatch(tr.scrollIntoView());
            return true;
          },
        },
      }),
    ];
  },
});

/** Task items with German checkbox labels; `[ ] ` also works in a bullet. */
const WikiTaskItem = TaskItem.extend({
  addInputRules() {
    return [
      // In a bullet item, `- [ ] ` would otherwise stay text: turn the item
      // into a task item instead.
      new InputRule({
        find: /^\s*\[([( |x])?\]\s$/,
        handler: ({ state, range, match, chain }) => {
          const $from = state.doc.resolve(range.from);
          if (
            $from.node(-1)?.type.name !== "listItem" ||
            $from.node(-2)?.type.name !== "bulletList"
          )
            return null;
          chain()
            .deleteRange(range)
            .liftListItem("listItem")
            .toggleTaskList()
            .updateAttributes("taskItem", { checked: match[1] === "x" })
            .run();
        },
      }),
      ...(this.parent?.() ?? []),
    ];
  },
});

/** A line break is a visible `\` at the end of the line (`<br>` in a table cell). */
const WikiHardBreak = HardBreak.extend({
  renderMarkdown: () => "\\\n",
});
const WikiTable = Table.extend({
  renderMarkdown(node, helpers, context) {
    const parent = this.parent as
      | ((...args: [JSONContent, typeof helpers, typeof context]) => string)
      | undefined;
    return (parent?.(node, helpers, context) ?? "").replace(/\\<br>/g, "<br>");
  },
}).configure({ resizable: false });

/** `==markiert==`; the text may contain single or escaped `=`. */
const WikiHighlight = Highlight.extend({
  markdownTokenizer: {
    name: "highlight",
    level: "inline",
    start: (src: string) => src.indexOf("=="),
    tokenize(src, _tokens, lexer) {
      const match =
        /^==(?![\s=])((?:\\[\s\S]|[^\\=]|=(?!=))*?(?:\\[\s\S]|[^\\=\s]))==(?!=)/.exec(
          src,
        );
      if (!match) return undefined;
      return {
        type: "highlight",
        raw: match[0],
        text: match[1],
        tokens: lexer.inlineTokens(match[1]),
      };
    },
  },
});

/** Plain web links whose text is the address are written as the bare address. */
const bareUrl = /^https?:\/\/[^\s<>()[\]`]*[^\s<>()[\]`.,;:!?'"*_~]$/;
const WikiLink = Link.extend({
  renderMarkdown: (node, helpers, context) => {
    const href = String(node.attrs?.href ?? "");
    const title = node.attrs?.title ?? "";
    if (
      !title &&
      context?.meta?.markText === href &&
      bareUrl.test(href) &&
      escapeText(href, false) === href
    )
      return helpers.renderChildren(node);
    const target = /[\s()<>]/.test(href) ? `<${href}>` : href;
    const text = helpers.renderChildren(node);
    return title
      ? `[${text}](${target} "${String(title).replace(/"/g, '\\"')}")`
      : `[${text}](${target})`;
  },
}).configure({
  // One rule for what a link may open, here and in the link bar.
  isAllowedUri: (url) => allowedHref(url),
  openOnClick: false,
  autolink: true,
  linkOnPaste: true,
  defaultProtocol: "https",
  HTMLAttributes: { rel: "noopener noreferrer nofollow", target: null },
});

/**
 * The schema of a wiki document. Shared by the editor, the static first
 * render and the round-trip tests, so all three read Markdown the same way.
 * The editor passes its own versions of blocks that need a node view.
 */
export function documentExtensions(
  views: Partial<
    Record<"codeBlock" | "image" | "callout" | "details", AnyExtension>
  > = {},
  language: Language = "en",
): AnyExtension[] {
  const t = translator(language);
  return [
    StarterKit.configure({
      codeBlock: false,
      hardBreak: false,
      link: false,
      underline: false,
      heading: { levels: [1, 2, 3, 4, 5, 6] },
    }),
    WikiHardBreak,
    WikiLink,
    WikiHighlight,
    views.codeBlock ?? WikiCodeBlock,
    TaskList,
    WikiTaskItem.configure({
      nested: true,
      a11y: {
        checkboxLabel: (node) =>
          t("webWiki.taskItemCheckbox", {
            label: node.textContent || t("webWiki.emptyTaskItem"),
          }),
      },
    }),
    TableKit.configure({ table: false }),
    WikiTable,
    views.image ?? WikiImage.configure({ language }),
    views.callout ?? Callout,
    views.details ??
      WikiDetails.configure({
        HTMLAttributes: { class: "wiki-details" },
        renderToggleButton: ({ element, isOpen }) => {
          element.setAttribute(
            "aria-label",
            isOpen ? t("webWiki.zuklappen") : t("webWiki.aufklappen"),
          );
          element.setAttribute("aria-expanded", String(isOpen));
          element.className = "wiki-details-toggle";
        },
      }),
    WikiDetailsSummary,
    WikiDetailsContent,
    RawBlock,
    RawInline,
    RawMarkdown,
    Markdown,
  ];
}

type Escaping = "minimal" | "strict";
type Encoder = (
  text: string,
  node: JSONContent,
  parent?: JSONContent,
) => string;

let escaping: Escaping = "minimal";
let manager: MarkdownManager | undefined;
let schema: Schema | undefined;
function markdown() {
  if (manager) return manager;
  const created = new MarkdownManager({ extensions: documentExtensions() });
  // The manager escapes every special character; agents read what people
  // write, so escape only where meaning would change (see escape.ts).
  const internals = created as unknown as { encodeTextForMarkdown: Encoder };
  const strict = internals.encodeTextForMarkdown.bind(created);
  internals.encodeTextForMarkdown = (text, node, parent) => {
    if (escaping === "strict") return strict(text, node, parent);
    const code = (node.marks ?? []).some(
      (mark) => mark.type === "code" || mark.type === "rawInline",
    );
    if (code || parent?.type === "codeBlock" || parent?.type === "rawBlock")
      return text;
    const siblings = parent?.content ?? [];
    let index = siblings.indexOf(node);
    if (index < 0)
      index = siblings.findIndex((child) => child.text === node.text);
    const lineStart = index <= 0 || siblings[index - 1]?.type === "hardBreak";
    return escapeText(text, lineStart);
  };
  manager = created;
  return created;
}
function documentSchema() {
  schema ??= getSchema(documentExtensions());
  return schema;
}

const lineBreak = /<br\s*\/?>/i;

/**
 * Inline `<br>` (line breaks inside table cells) becomes a hard break in the
 * browser but stays literal text where there is no DOM. Split it by hand so
 * the server render and the first client render agree.
 */
function splitLineBreaks(node: JSONContent): JSONContent {
  if (!node.content) return node;
  if (node.type === "codeBlock" || node.type === "rawBlock") return node;
  return {
    ...node,
    content: node.content.flatMap((child): JSONContent[] => {
      if (child.type !== "text" || !child.text || !lineBreak.test(child.text))
        return [splitLineBreaks(child)];
      if (child.marks?.some((mark) => mark.type === "code")) return [child];
      return child.text
        .split(new RegExp(lineBreak, "gi"))
        .flatMap((text, index) => [
          ...(index ? [{ type: "hardBreak" }] : []),
          ...(text ? [{ ...child, text }] : []),
        ]);
    }),
  };
}

const lists = new Set(["bulletList", "orderedList", "taskList"]);
/**
 * Two lists of the same kind next to each other are one list once written
 * as Markdown; merge them right away so reading is stable.
 */
function mergeLists(node: JSONContent): JSONContent {
  if (!node.content) return node;
  const content: JSONContent[] = [];
  for (const child of node.content.map(mergeLists)) {
    const previous = content.at(-1);
    if (
      previous &&
      child.type &&
      lists.has(child.type) &&
      previous.type === child.type &&
      child.type !== "orderedList"
    )
      content[content.length - 1] = {
        ...previous,
        content: [...(previous.content ?? []), ...(child.content ?? [])],
      };
    else content.push(child);
  }
  return { ...node, content };
}

/** Markdown to editor JSON, without an editor (static render, tests). */
export function parseMarkdown(source: string): JSONContent {
  const doc = mergeLists(splitLineBreaks(markdown().parse(source)));
  if (!doc.content?.length) doc.content = [{ type: "paragraph" }];
  return doc;
}

function render(json: JSONContent, mode: Escaping) {
  escaping = mode;
  try {
    return tidyMarkdown(markdown().serialize(json));
  } finally {
    escaping = "minimal";
  }
}

function sameDocument(a: JSONContent, b: JSONContent) {
  try {
    const schema = documentSchema();
    return schema.nodeFromJSON(a).eq(schema.nodeFromJSON(b));
  } catch {
    return false;
  }
}

/**
 * Editor JSON to the Markdown that is stored. Text is escaped only where
 * needed; if reading the result back would differ from the document while
 * escaping everything would not, the fully escaped form is stored instead.
 */
export function serializeMarkdown(json: JSONContent) {
  const minimal = render(json, "minimal");
  if (sameDocument(parseMarkdown(minimal), json)) return minimal;
  const strict = render(json, "strict");
  return sameDocument(parseMarkdown(strict), json) ? strict : minimal;
}

/**
 * The Markdown to store after an edit of a page whose stored text is
 * `original`: top-level blocks the edit left alone keep their text as
 * written (reference definitions, `*` bullets, setext headings …), only the
 * changed run of blocks is written fresh. When the stored text does not
 * line up block by block, the whole document is written fresh.
 */
export function writeBack(original: string, json: JSONContent): string {
  const fresh = serializeMarkdown(json);
  // What the fresh text reads as (no trailing empty line, …): the result
  // has to read the same.
  const target = parseMarkdown(fresh);
  const schema = documentSchema();
  const tokens = markdown().instance.lexer(original);
  if (tokens.map((token) => token.raw).join("") !== original) return fresh;
  const pieces: { start: number; end: number; blocks: number }[] = [];
  let at = 0;
  for (const token of tokens) {
    const start = at;
    at += token.raw.length;
    // Definitions show nothing; every other block is one node.
    if (token.type !== "space")
      pieces.push({ start, end: at, blocks: token.type === "def" ? 0 : 1 });
  }
  /** The stored text of pieces `from` to `to`, with its own spacing. */
  const written = (from: number, to: number) =>
    from < to
      ? original
          .slice(pieces[from].start, pieces[to - 1].end)
          .replace(/^\n+/, "")
          .trimEnd()
      : "";
  const before = schema.nodeFromJSON(parseMarkdown(original));
  const after = schema.nodeFromJSON(target);
  if (
    pieces.reduce((sum, piece) => sum + piece.blocks, 0) !== before.childCount
  )
    return fresh;
  const same = (from: number, to: number) =>
    to < after.childCount && before.child(from).eq(after.child(to));

  let head = 0;
  let old = 0;
  while (head < pieces.length && (!pieces[head].blocks || same(old, old))) {
    old += pieces[head].blocks;
    head++;
  }
  let tail = pieces.length;
  let oldEnd = before.childCount;
  let newEnd = after.childCount;
  while (tail > head) {
    const { blocks } = pieces[tail - 1];
    if (blocks && (newEnd <= old || !same(oldEnd - 1, newEnd - 1))) break;
    oldEnd -= blocks;
    newEnd -= blocks;
    tail--;
  }
  const changed: JSONContent[] = [];
  for (let i = old; i < newEnd; i++) changed.push(after.child(i).toJSON());
  const text = [
    written(0, head),
    changed.length ? serializeMarkdown({ type: "doc", content: changed }) : "",
    // Definitions between changed blocks stay; links may still use them.
    ...pieces
      .map((piece, index) => (piece.blocks ? "" : written(index, index + 1)))
      .slice(head, tail),
    written(tail, pieces.length),
  ]
    .filter(Boolean)
    .join("\n\n");
  return sameDocument(parseMarkdown(text), target) ? text : fresh;
}
