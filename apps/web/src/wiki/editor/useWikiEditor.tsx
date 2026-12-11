import { useRouter } from "@tanstack/react-router";
import { type Editor, Extension } from "@tiptap/core";
import { FileHandler } from "@tiptap/extension-file-handler";
import { Placeholder } from "@tiptap/extensions";
import type { Node as PMNode } from "@tiptap/pm/model";
import { Plugin, PluginKey, Selection } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import {
  EditorContent,
  ReactNodeViewRenderer,
  useEditor,
  useEditorState,
} from "@tiptap/react";
import { renderToReactElement } from "@tiptap/static-renderer/pm/react";
import { useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useLanguage, useT } from "../../i18n";
import { useWorkspaceLanguage } from "../../shell/data";
import { usePhone } from "../../ui/media";
import { BlockHandle } from "./BlockHandle";
import { blockBoundary } from "./blocks";
import {
  LinkBar,
  LinkEditor,
  PhoneBar,
  SelectionToolbar,
  TableBar,
} from "./Chrome";
import { CodeBlockView } from "./CodeBlockView";
import { documentExtensions, parseMarkdown, WikiCodeBlock } from "./extensions";
import { allowedHref } from "./nodes";
import { LinkPicker, type PickItem, SlashCommand } from "./SlashMenu";
import { insertFiles, pickFiles } from "./uploads";
import { viewExtensions } from "./views";

/** False during SSR and the hydration render, true afterwards. */
export function useHydrated() {
  return useSyncExternalStore(
    () => () => {},
    () => true,
    () => false,
  );
}

/**
 * The document as static markup, for the server render and the first client
 * render; the editor replaces it with the same markup right after hydration.
 */
export function StaticDoc({ markdown }: { markdown: string }) {
  const language = useLanguage();
  const content = useMemo(
    () =>
      renderToReactElement({
        extensions: documentExtensions({}, language),
        content: parseMarkdown(markdown),
        options: {
          nodeMapping: {
            // The editor owns the checkbox; here it is only shown.
            taskItem: ({ node, children }) => (
              <li data-type="taskItem" data-checked={node.attrs.checked}>
                <label>
                  <input
                    type="checkbox"
                    checked={!!node.attrs.checked}
                    readOnly
                  />
                  <span />
                </label>
                <div>{children}</div>
              </li>
            ),
          },
        },
      }),
    [markdown, language],
  );
  return (
    <div className="tiptap ProseMirror wiki-prose" aria-busy="true">
      {content}
    </div>
  );
}

/**
 * Applies a newer server version in place: only the changed range is
 * replaced, so the cursor, scroll and undo history of the reader stay.
 */
export function applyMarkdown(editor: Editor, markdown: string) {
  const next = editor.schema.nodeFromJSON(parseMarkdown(markdown));
  const current = editor.state.doc;
  const start = current.content.findDiffStart(next.content);
  if (start === null) return false;
  const end = current.content.findDiffEnd(next.content);
  let endA = end?.a ?? current.content.size;
  let endB = end?.b ?? next.content.size;
  const overlap = start - Math.min(endA, endB);
  if (overlap > 0) {
    endA += overlap;
    endB += overlap;
  }
  const tr = editor.state.tr.replace(start, endA, next.slice(start, endB));
  tr.setMeta("addToHistory", false);
  tr.setMeta("preventUpdate", true);
  editor.view.dispatch(tr);
  return true;
}

/** Moves the top-level block with the cursor up or down (⌘⇧↑/↓). */
function moveBlock(editor: Editor, direction: -1 | 1) {
  const { state } = editor;
  const { $from } = state.selection;
  if ($from.depth < 1) return false;
  const index = $from.index(0);
  const target = index + direction;
  if (target < 0 || target >= state.doc.childCount) return true;
  const start = $from.before(1);
  const node = state.doc.child(index);
  const other = state.doc.child(target);
  const offset = state.selection.from - start;
  const tr = state.tr.delete(start, start + node.nodeSize);
  const at = direction < 0 ? start - other.nodeSize : start + other.nodeSize;
  tr.insert(at, node);
  tr.setSelection(
    Selection.near(tr.doc.resolve(Math.min(at + offset, tr.doc.content.size))),
  );
  editor.view.dispatch(tr.scrollIntoView());
  return true;
}

const person = /(^|[\s(])@([a-z0-9][a-z0-9_-]{1,40})/gi;
/** `@handle` of a known person or agent reads as a name (title shows it). */
function PersonMarks(names: () => Map<string, string>) {
  const key = new PluginKey<DecorationSet>("wikiPeople");
  const decorate = (doc: PMNode) => {
    const known = names();
    const found: Decoration[] = [];
    doc.descendants((node, pos, parent) => {
      if (!node.isText || !node.text || parent?.type.spec.code) return;
      if (node.marks.some((mark) => mark.type.name === "code")) return;
      for (const match of node.text.matchAll(person)) {
        const name = known.get(match[2].toLowerCase());
        if (!name) continue;
        const from = pos + (match.index ?? 0) + match[1].length;
        found.push(
          Decoration.inline(from, from + match[2].length + 1, {
            class: "wiki-person",
            title: name,
          }),
        );
      }
    });
    return DecorationSet.create(doc, found);
  };
  return Extension.create({
    name: "wikiPeople",
    addProseMirrorPlugins() {
      return [
        new Plugin<DecorationSet>({
          key,
          state: {
            init: (_, state) => decorate(state.doc),
            apply: (tr, set) => (tr.docChanged ? decorate(tr.doc) : set),
          },
          props: { decorations: (state) => key.getState(state) },
        }),
      ];
    },
  });
}

const markdownish =
  /(^|\n)\s{0,3}(#{1,6}\s|[-*+]\s|\d+[.)]\s|>\s|```|~~~|\|.*\|)|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\([^)\n]+\)/;
const richBlocks = /<(h[1-6]|ul|ol|li|table|blockquote|pre|p)[\s>]/i;

type Callbacks = {
  onChange: (editor: Editor) => void;
  onUploads: (delta: number) => void;
  onLeaveTop: () => void;
  onNewSubpage: (editor: Editor) => void;
  lookup: (query: string) => Promise<PickItem[]>;
  people: () => Map<string, string>;
  openLink: () => void;
  navigate: (href: string) => void;
};

/**
 * The Tiptap editor of a wiki page: Markdown in and out, block menu,
 * `[[`/`@` link picker, Markdown typing and paste, file drop and paste,
 * ⌘K for links, ⌘⇧↑/↓ to move a block, Esc leaves the text.
 */
export function useWikiEditor(
  options: Omit<Callbacks, "openLink" | "navigate"> & { markdown: string },
) {
  const t = useT();
  const language = useLanguage();
  const workspaceLanguage = useWorkspaceLanguage();
  const workspaceLanguageRef = useRef(workspaceLanguage);
  workspaceLanguageRef.current = workspaceLanguage;
  const hydrated = useHydrated();
  const router = useRouter();
  const callbacks = useRef<Callbacks>({
    ...options,
    openLink: () => {},
    navigate: (href) => router.history.push(href),
  });
  Object.assign(callbacks.current, options);
  const editorRef = useRef<Editor | null>(null);

  const editor = useEditor(
    {
      immediatelyRender: hydrated,
      shouldRerenderOnTransaction: false,
      content: parseMarkdown(options.markdown),
      extensions: [
        ...documentExtensions(
          {
            codeBlock: WikiCodeBlock.extend({
              addNodeView: () => ReactNodeViewRenderer(CodeBlockView),
            }),
            ...viewExtensions,
          },
          language,
        ),
        Placeholder.configure({
          includeChildren: true,
          placeholder: ({ editor: e, node }) => {
            if (node.type.name === "heading")
              return t("webWiki.ueberschrift", { level: node.attrs.level });
            if (node.type.name === "detailsSummary")
              return t("errors.fieldTitle");
            if (node.type.name !== "paragraph") return "";
            return e.isEmpty
              ? t("webWiki.schreibLosOderTippe")
              : t("webWiki.tippeFuerBloecke");
          },
        }),
        FileHandler.configure({
          onDrop: (e, files, pos) =>
            void insertFiles(
              e,
              files,
              blockBoundary(e.state.doc, pos),
              (d) => callbacks.current.onUploads(d),
              true,
            ),
          onPaste: (e, files) =>
            void insertFiles(e, files, undefined, (d) =>
              callbacks.current.onUploads(d),
            ),
        }),
        SlashCommand(
          {
            upload: (e) => pickFiles(e, (d) => callbacks.current.onUploads(d)),
            newSubpage: (e) => callbacks.current.onNewSubpage(e),
          },
          t,
          () => workspaceLanguageRef.current,
        ),
        LinkPicker((query) => callbacks.current.lookup(query), t),
        PersonMarks(() => callbacks.current.people()),
        Extension.create({
          name: "wikiKeys",
          addKeyboardShortcuts() {
            return {
              "Mod-k": () => {
                callbacks.current.openLink();
                return true;
              },
              "Mod-Shift-ArrowUp": ({ editor: e }) => moveBlock(e, -1),
              "Mod-Shift-ArrowDown": ({ editor: e }) => moveBlock(e, 1),
            };
          },
        }),
      ],
      editorProps: {
        attributes: {
          class: "wiki-prose",
          "aria-label": t("webWiki.textDerSeite"),
          "aria-multiline": "true",
          role: "textbox",
        },
        handleClick: (_view, _pos, event) => {
          const link = (event.target as HTMLElement).closest("a");
          const href = link?.getAttribute("href");
          if (!href || !allowedHref(href)) return false;
          const internal = href.startsWith("/") && !href.startsWith("/api/");
          if (internal) {
            event.preventDefault();
            if (event.metaKey || event.ctrlKey)
              window.open(href, "_blank", "noopener");
            else callbacks.current.navigate(href);
            return true;
          }
          if (event.metaKey || event.ctrlKey) {
            event.preventDefault();
            window.open(href, "_blank", "noopener,noreferrer");
            return true;
          }
          return false;
        },
        handlePaste: (view, event) => {
          const text = event.clipboardData?.getData("text/plain") ?? "";
          const html = event.clipboardData?.getData("text/html") ?? "";
          if (!text || !markdownish.test(text)) return false;
          if (html && richBlocks.test(html)) return false;
          if (view.state.selection.$from.parent.type.spec.code) return false;
          const doc = parseMarkdown(text);
          const e = editorRef.current;
          if (!e) return false;
          e.chain()
            .focus()
            .insertContent(doc.content ?? [])
            .run();
          return true;
        },
        handleKeyDown: (view, event) => {
          if (event.key === "Escape") {
            (view.dom as HTMLElement).blur();
            return true;
          }
          if (event.key === "ArrowUp" && view.state.selection.empty) {
            const { $from } = view.state.selection;
            if ($from.index(0) === 0 && view.endOfTextblock("up")) {
              callbacks.current.onLeaveTop();
              return true;
            }
          }
          return false;
        },
      },
      onUpdate: ({ editor: e }) => callbacks.current.onChange(e),
    },
    [],
  );
  editorRef.current = editor;
  return { editor, callbacks };
}

/**
 * The page text with everything around it: the block handle, the
 * Formatleiste over a selection, the link field (⌘K) and link bar, the table
 * bar and, on phones, the bar on the keyboard.
 */
export function WikiEditor({
  editor,
  callbacks,
}: {
  editor: Editor;
  callbacks: React.RefObject<Callbacks>;
}) {
  const frame = useRef<HTMLDivElement>(null);
  const [linkOpen, setLinkOpen] = useState(false);
  const phone = usePhone();
  const focused = useEditorState({
    editor,
    selector: ({ editor: e }) => e.isFocused,
  });
  callbacks.current.openLink = () => setLinkOpen(true);
  return (
    <div ref={frame} className="wiki-frame relative">
      <EditorContent editor={editor} />
      <BlockHandle editor={editor} frame={frame} />
      <SelectionToolbar
        editor={editor}
        hidden={linkOpen}
        onLink={() => setLinkOpen(true)}
      />
      <LinkEditor
        editor={editor}
        open={linkOpen}
        onClose={() => setLinkOpen(false)}
      />
      <LinkBar
        editor={editor}
        hidden={linkOpen}
        onEdit={() => setLinkOpen(true)}
        onOpen={(href) =>
          !allowedHref(href)
            ? undefined
            : href.startsWith("/") && !href.startsWith("/api/")
              ? callbacks.current.navigate(href)
              : window.open(href, "_blank", "noopener,noreferrer")
        }
      />
      <TableBar editor={editor} />
      <PhoneBar
        editor={editor}
        visible={phone && (focused || linkOpen)}
        onLink={() => setLinkOpen(true)}
      />
    </div>
  );
}
