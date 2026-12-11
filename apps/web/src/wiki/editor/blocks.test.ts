import { getSchema } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { EditorState } from "@tiptap/pm/state";
import { tableEditing } from "@tiptap/pm/tables";
import { describe, expect, it } from "vitest";
import { blockBoundary, mapThrough } from "./blocks";
import {
  documentExtensions,
  parseMarkdown,
  serializeMarkdown,
} from "./extensions";

const schema = getSchema(documentExtensions());
const doc = (markdown: string) => schema.nodeFromJSON(parseMarkdown(markdown));
/** The position `offset` characters into the first text containing `word`. */
function inWord(node: PmNode, word: string, offset = 2) {
  let at = -1;
  node.descendants((child, pos) => {
    if (at < 0 && child.isText && child.text?.includes(word))
      at = pos + (child.text?.indexOf(word) ?? 0) + offset;
  });
  return at;
}
/** The page after dropping an image at `pos`, saved and opened again. */
function dropAndReload(page: PmNode, pos: number) {
  const image = schema.nodes.image.create({ src: "/api/v1/files/x" });
  const at = blockBoundary(page, pos);
  const dropped = page.replace(
    at,
    at,
    schema.nodes.doc.create(null, image).slice(0),
  );
  const reloaded = doc(serializeMarkdown(dropped.toJSON()));
  return { dropped, reloaded };
}

describe("an image dropped into a wiki page", () => {
  it("lands beside its paragraph, never inside a word", () => {
    const page = doc("Ticket eins\n\nzwei");
    // "Ticket eins" fills 1..12; its paragraph spans 0..13.
    expect(blockBoundary(page, 3)).toBe(0);
    expect(blockBoundary(page, 10)).toBe(13);
    expect(blockBoundary(page, 13)).toBe(13);
  });

  // Near the end of the word, where the old rule put the image into the
  // cell or after the item's paragraph.
  it.each([
    ["a table cell", "| a | b |\n| --- | --- |\n| Ticket | zwei |", "Ticket"],
    ["a list item", "- Ticket eins\n- zwei", "eins"],
    ["a task", "- [ ] Ticket eins\n- [ ] zwei", "eins"],
  ])("in %s stays where it was after save and reload", (_, markdown, word) => {
    const page = doc(markdown);
    const at = inWord(page, word, word.length - 1);
    const { dropped, reloaded } = dropAndReload(page, at);
    expect(reloaded.eq(dropped)).toBe(true);
  });

  it("keeps its spot when a plugin repairs a table in front of it", () => {
    const cell = (text: string) => ({
      type: "tableCell",
      content: [{ type: "paragraph", content: [{ type: "text", text }] }],
    });
    // A table missing a cell, then a short paragraph the files go after.
    let state = EditorState.create({
      doc: schema.nodeFromJSON({
        type: "doc",
        content: [
          {
            type: "table",
            content: [
              { type: "tableRow", content: [cell("a"), cell("b")] },
              { type: "tableRow", content: [cell("c")] },
            ],
          },
          { type: "paragraph", content: [{ type: "text", text: "Hi" }] },
          { type: "paragraph", content: [{ type: "text", text: "Ende" }] },
        ],
      }),
      plugins: [tableEditing()],
    });
    let at = blockBoundary(state.doc, inWord(state.doc, "Hi", 2));
    const apply = (tr: ReturnType<typeof state.tr.insert>) => {
      const result = state.applyTransaction(tr);
      state = result.state;
      at = mapThrough(at, result.transactions);
      return result.transactions.length;
    };
    // Typing in the table while the upload runs; the plugin adds the cell.
    expect(apply(state.tr.insertText("x", 3))).toBe(2);
    for (const src of ["/eins", "/zwei"]) {
      at = blockBoundary(state.doc, at);
      apply(state.tr.insert(at, schema.nodes.image.create({ src })));
    }
    const order = state.doc.children.map((n) => n.attrs.src ?? n.textContent);
    expect(order).toEqual(["xabc", "Hi", "/eins", "/zwei", "Ende"]);
  });
});
