import {
  Extension,
  type JSONContent,
  Mark,
  type MarkdownToken,
  mergeAttributes,
  Node,
} from "@tiptap/core";
import {
  Details,
  DetailsContent,
  DetailsSummary,
} from "@tiptap/extension-details";
import Image from "@tiptap/extension-image";
import type { DOMOutputSpec } from "@tiptap/pm/model";
import { type Language, type PlainKey, translator } from "@zack/i18n";

/**
 * Wiki blocks beyond the starter kit, each with the Markdown an agent reads
 * and writes (see `docs/wiki.md`). Node views for the editor live next to
 * the editor; these definitions are shared with the static render and tests.
 */

export const CALLOUT_KINDS = [
  "note",
  "tip",
  "important",
  "warning",
  "caution",
] as const;
export type CalloutKind = (typeof CALLOUT_KINDS)[number];
export const calloutLabels: Record<CalloutKind, PlainKey> = {
  note: "webWiki.hinweis",
  tip: "webWiki.calloutTip",
  important: "webWiki.calloutImportant",
  warning: "webWiki.warnung",
  caution: "webWiki.calloutCaution",
};
/** One glyph per kind; the colour comes from the existing lights (CSS). */
export const calloutGlyph: Record<CalloutKind, string> = {
  note: "i",
  tip: "✓",
  important: "!",
  warning: "!",
  caution: "×",
};
const calloutKind = (value: unknown): CalloutKind =>
  CALLOUT_KINDS.includes(value as CalloutKind)
    ? (value as CalloutKind)
    : "note";

/** Prefixes every line with `> ` (an empty line with `>`). */
function quote(markdown: string) {
  return markdown
    .split("\n")
    .map((line) => (line.trim() ? `> ${line}` : ">"))
    .join("\n");
}

const alert =
  /^ {0,3}>[ \t]*\[!(note|tip|important|warning|caution)\][ \t]*(?:\n|$)((?: {0,3}>.*(?:\n|$))*)/i;

/**
 * A highlighted box. Markdown: a GitHub alert,
 * `> [!NOTE]` / `[!TIP]` / `[!IMPORTANT]` / `[!WARNING]` / `[!CAUTION]`.
 */
export const Callout = Node.create({
  name: "callout",
  group: "block",
  content: "block+",
  defining: true,
  addAttributes() {
    return {
      kind: {
        default: "note",
        parseHTML: (element) => calloutKind(element.getAttribute("data-kind")),
        renderHTML: (attributes) => ({ "data-kind": attributes.kind }),
      },
    };
  },
  parseHTML() {
    return [
      {
        tag: 'aside[data-type="callout"]',
        contentElement: ".wiki-callout-body",
      },
    ];
  },
  renderHTML({ node, HTMLAttributes }) {
    return [
      "aside",
      mergeAttributes(HTMLAttributes, {
        "data-type": "callout",
        class: "wiki-callout",
      }),
      [
        "span",
        { class: "wiki-callout-mark" },
        [
          "span",
          { class: "wiki-callout-glyph" },
          calloutGlyph[calloutKind(node.attrs.kind)],
        ],
      ],
      ["div", { class: "wiki-callout-body" }, 0],
    ];
  },
  markdownTokenizer: {
    name: "callout",
    level: "block",
    start: (src: string) => {
      const match =
        /^ {0,3}>[ \t]*\[!(?:note|tip|important|warning|caution)\]/im.exec(src);
      return match ? match.index : -1;
    },
    tokenize(src, _tokens, lexer) {
      const match = alert.exec(src);
      if (!match) return undefined;
      const body = match[2]
        .replace(/\n$/, "")
        .split("\n")
        .map((line) => line.replace(/^ {0,3}> ?/, ""))
        .join("\n");
      return {
        type: "callout",
        raw: match[0],
        kind: match[1].toLowerCase(),
        tokens: lexer.blockTokens(body),
      };
    },
  },
  parseMarkdown: (token: MarkdownToken, helpers) => {
    const content = helpers.parseChildren(token.tokens ?? []);
    return helpers.createNode(
      "callout",
      { kind: calloutKind(token.kind) },
      content.length ? content : [{ type: "paragraph" }],
    );
  },
  renderMarkdown: (node, helpers) => {
    const kind = calloutKind(node.attrs?.kind).toUpperCase();
    const body = helpers.renderChildren(node.content ?? [], "\n\n");
    return `> [!${kind}]\n${quote(body)}`;
  },
  addCommands() {
    return {
      setCallout:
        (kind: CalloutKind = "note") =>
        ({ commands }) =>
          commands.wrapIn(this.name, { kind }),
    };
  },
});

declare module "@tiptap/core" {
  interface Commands<ReturnType> {
    callout: { setCallout: (kind?: CalloutKind) => ReturnType };
  }
}

/** Finds the `</details>` that closes the first `<details>`, nesting aware. */
function detailsEnd(src: string) {
  const tags = /<(\/?)details\b[^>]*>/gi;
  let depth = 0;
  for (let match = tags.exec(src); match; match = tags.exec(src)) {
    depth += match[1] ? -1 : 1;
    if (depth === 0) return { start: match.index, end: tags.lastIndex };
  }
  return null;
}

/**
 * A toggle. Markdown: `<details>`, `<summary>Titel</summary>`, a blank line,
 * the content, a blank line, `</details>` (renders on GitHub too). Whether
 * it is open is not stored.
 */
export const WikiDetails = Details.extend({
  markdownTokenizer: {
    name: "details",
    level: "block",
    start: (src: string) => {
      const match = /^ {0,3}<details[\s>]/im.exec(src);
      return match ? match.index : -1;
    },
    tokenize(src, _tokens, lexer) {
      const open = /^ {0,3}<details(?:\s[^>]*)?>[ \t]*/i.exec(src);
      if (!open) return undefined;
      const end = detailsEnd(src);
      if (!end) return undefined;
      let inner = src.slice(open[0].length, end.start);
      const summary =
        /^\s*<summary(?:\s[^>]*)?>([\s\S]*?)<\/summary>[ \t]*/i.exec(inner);
      if (summary) inner = inner.slice(summary[0].length);
      const rest = /^[ \t]*(?:\n|$)/.exec(src.slice(end.end));
      return {
        type: "details",
        raw: src.slice(0, end.end + (rest?.[0].length ?? 0)),
        summary: lexer.inlineTokens(summary?.[1].trim() ?? ""),
        tokens: lexer.blockTokens(inner.replace(/^\s*\n/, "").trimEnd()),
      };
    },
  },
  parseMarkdown: (token: MarkdownToken, helpers) => {
    const content = helpers.parseChildren(token.tokens ?? []);
    return helpers.createNode("details", undefined, [
      {
        type: "detailsSummary",
        content: helpers.parseInline(token.summary as MarkdownToken[]),
      },
      {
        type: "detailsContent",
        content: content.length ? content : [{ type: "paragraph" }],
      },
    ]);
  },
  renderMarkdown: (node, helpers) => {
    const [summary, content] = node.content ?? [];
    const title = summary?.content
      ? helpers.renderChildren(summary.content)
      : "";
    const body = content?.content
      ? helpers.renderChildren(content.content, "\n\n")
      : "";
    return `<details>\n<summary>${title}</summary>\n\n${body}\n\n</details>`;
  },
});

/** Summary and content are written by the toggle itself. */
const silent = {
  markdownTokenizer: null,
  parseMarkdown: null,
  renderMarkdown: null,
} as unknown as Record<string, never>;
export const WikiDetailsSummary = DetailsSummary.extend(silent);
export const WikiDetailsContent = DetailsContent.extend(silent);

/**
 * Text kept exactly as it was written: raw HTML blocks, front matter and
 * footnote definitions. Shown and edited as source.
 */
export const RawBlock = Node.create({
  name: "rawBlock",
  group: "block",
  content: "text*",
  marks: "",
  code: true,
  defining: true,
  markdownTokenName: "html",
  parseHTML() {
    return [{ tag: "pre[data-type='raw']", preserveWhitespace: "full" }];
  },
  renderHTML({ HTMLAttributes }) {
    return [
      "pre",
      mergeAttributes(HTMLAttributes, {
        "data-type": "raw",
        class: "wiki-code wiki-raw",
      }),
      ["code", 0],
    ];
  },
  parseMarkdown: (token: MarkdownToken) => {
    const text = String(token.raw ?? token.text ?? "").replace(/\s+$/, "");
    return token.block && text
      ? { type: "rawBlock", content: [{ type: "text", text }] }
      : [];
  },
  renderMarkdown: (node) =>
    (node.content ?? []).map((child) => child.text ?? "").join(""),
});

/** Front matter at the very start and footnote definitions stay as written. */
export const RawMarkdown = Extension.create({
  name: "rawMarkdown",
  markdownTokenizer: {
    name: "rawMarkdown",
    level: "block",
    start: (src: string) => {
      const match = /^\[\^[^\]\n]+\]:/m.exec(src);
      return match ? match.index : -1;
    },
    tokenize(src, tokens) {
      const front =
        tokens.length === 0
          ? /^---\n[\s\S]*?\n(?:---|\.\.\.)[ \t]*(?:\n|$)/.exec(src)
          : null;
      const footnote = /^\[\^[^\]\n]+\]:.*(?:\n(?: {2,}|\t).*)*(?:\n|$)/.exec(
        src,
      );
      const match = front ?? footnote;
      if (!match) return undefined;
      return { type: "rawMarkdown", raw: match[0], text: match[0] };
    },
  },
  parseMarkdown: (token: MarkdownToken) => ({
    type: "rawBlock",
    content: [{ type: "text", text: String(token.text).replace(/\s+$/, "") }],
  }),
});

/**
 * Inline HTML an agent wrote (`<kbd>`, `<sub>`, `<span …>`) stays exactly as
 * written: shown as source, never re-encoded. `<br>` is a line break instead.
 */
export const RawInline = Mark.create({
  name: "rawInline",
  excludes: "_",
  code: true,
  inclusive: false,
  parseHTML() {
    return [{ tag: "code[data-type='raw']" }];
  },
  renderHTML({ HTMLAttributes }) {
    return [
      "code",
      mergeAttributes(HTMLAttributes, {
        "data-type": "raw",
        class: "wiki-raw-inline",
      }),
      0,
    ];
  },
  markdownTokenizer: {
    name: "rawInline",
    level: "inline",
    start: (src: string) => {
      const match = /<(?:\/?[A-Za-z][\w-]*[\s/>]|!--)/.exec(src);
      return match ? match.index : -1;
    },
    tokenize(src) {
      const match =
        /^(?:<!--[\s\S]*?-->|<\/?(?!br\b)[A-Za-z][\w-]*(?:\s+[^<>]*?)?\/?>)/i.exec(
          src,
        );
      if (!match) return undefined;
      return { type: "rawInline", raw: match[0], text: match[0] };
    },
  },
  parseMarkdown: (token: MarkdownToken, helpers) =>
    helpers.applyMark("rawInline", [
      helpers.createTextNode(String(token.text)),
    ]),
  renderMarkdown: (node, helpers) => helpers.renderChildren(node),
});

const widthTitle = /^=(\d{2,4})$/;

const openable = new Set(["http", "https", "mailto", "tel"]);
/**
 * Whether a link may be opened: an address here (no scheme), the web, mail
 * or phone. Anything else (`javascript:`, `data:` …) is shown, not opened.
 */
export function allowedHref(href: unknown): href is string {
  if (typeof href !== "string") return false;
  // A browser drops control characters and spaces ("java\tscript:").
  const plain = Array.from(href)
    .filter((char) => char > " ")
    .join("");
  const scheme = /^([a-z][a-z\d+.-]*):/i.exec(plain);
  return !scheme || openable.has(scheme[1].toLowerCase());
}
/**
 * Only the workspace's own files load by themselves: an image from anywhere
 * else would tell that server who reads the page. Those stay a link.
 */
export function attachmentSrc(src: unknown): src is string {
  return typeof src === "string" && /^\/api\/v1\/files\/[\w-]+$/.test(src);
}
/** The line shown instead of an image from elsewhere. */
export function externalImage(src: unknown, language: Language): DOMOutputSpec {
  const href = String(src ?? "");
  return [
    "a",
    {
      class: "wiki-image-external",
      ...(allowedHref(href) ? { href } : {}),
      target: "_blank",
      rel: "noopener noreferrer nofollow",
    },
    translator(language)("webWiki.externesBild", { href }),
  ];
}

/** Markdown-safe image text and URL. */
function imageAlt(text: string) {
  return text.replace(/([\\[\]])/g, "\\$1").replace(/\n/g, " ");
}
function imageSrc(src: string) {
  return /[\s()<>]/.test(src)
    ? `<${src.replace(/[<>]/g, encodeURIComponent)}>`
    : src;
}

/**
 * Images with a caption (the alt text, shown below) and an optional width.
 * Markdown: `![Bildunterschrift](/api/v1/files/…)`, with a set width
 * `![Bildunterschrift](/api/v1/files/… "=480")`.
 */
export const WikiImage = Image.extend<
  import("@tiptap/extension-image").ImageOptions & { language: Language }
>({
  addOptions() {
    return {
      inline: false,
      allowBase64: false,
      HTMLAttributes: {},
      resize: false,
      ...this.parent?.(),
      language: "en",
    };
  },
  addAttributes() {
    return {
      ...this.parent?.(),
      width: {
        default: null,
        parseHTML: (element) => {
          const width = Number(element.getAttribute("width"));
          return Number.isFinite(width) && width > 0 ? width : null;
        },
        renderHTML: (attributes) =>
          attributes.width ? { width: attributes.width } : {},
      },
    };
  },
  renderHTML({ node, HTMLAttributes }) {
    const { width, ...rest } = HTMLAttributes;
    return [
      "figure",
      { class: "wiki-figure" },
      [
        "div",
        node.attrs.width
          ? {
              class: "wiki-image-frame is-sized",
              style: `width:${node.attrs.width}px`,
            }
          : { class: "wiki-image-frame" },
        attachmentSrc(rest.src)
          ? ["img", mergeAttributes(this.options.HTMLAttributes, rest)]
          : externalImage(rest.src, this.options.language),
      ],
      ...(node.attrs.alt
        ? [["figcaption", { class: "wiki-caption" }, node.attrs.alt]]
        : []),
    ] as DOMOutputSpec;
  },
  parseMarkdown: (token: MarkdownToken, helpers) => {
    const title = typeof token.title === "string" ? token.title : "";
    const width = widthTitle.exec(title);
    return helpers.createNode("image", {
      src: token.href,
      alt: token.text || null,
      title: width ? null : title || null,
      width: width ? Number(width[1]) : null,
    });
  },
  renderMarkdown: (node) => {
    const attrs = node.attrs ?? {};
    const title = attrs.width
      ? `=${Math.round(attrs.width)}`
      : (attrs.title ?? "");
    const target = imageSrc(String(attrs.src ?? ""));
    const suffix = title ? ` "${String(title).replace(/"/g, '\\"')}"` : "";
    return `![${imageAlt(String(attrs.alt ?? ""))}](${target}${suffix})`;
  },
});

/** For tests: the plain text of a JSON node. */
export function textOf(node: JSONContent): string {
  return node.text ?? (node.content ?? []).map(textOf).join("");
}
