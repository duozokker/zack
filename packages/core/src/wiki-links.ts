import { Marked } from "marked";

// The same Markdown reader (and version) the wiki editor uses, so a link
// counts here exactly when the page shows it as a link.
const reader = new Marked({ gfm: true });
const target =
  /^(https?:\/\/[^/?#\s]+)?\/wiki\/([a-z0-9][a-z0-9-]{0,79})(?=[/?#]|$)/i;

/**
 * The wiki pages a Markdown body links to: every link the editor shows
 * (inline, reference, `<…>` and bare web addresses) whose destination is
 * `/wiki/<slug>`. Absolute links count only when they point at this
 * workspace (`origin`). Code, images and raw HTML are not links.
 */
export function wikiLinks(markdown: string, origin?: string): Set<string> {
  const host = origin?.replace(/\/+$/, "").toLowerCase();
  const slugs = new Set<string>();
  reader.walkTokens(reader.lexer(markdown), (token) => {
    if (token.type !== "link") return;
    const match = target.exec(token.href.trim());
    if (!match) return;
    const [, absolute, slug] = match;
    if (absolute && absolute.toLowerCase() !== host) return;
    slugs.add(slug.toLowerCase());
  });
  return slugs;
}
