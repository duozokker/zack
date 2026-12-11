import { type Editor, Extension, type Range } from "@tiptap/core";
import { PluginKey } from "@tiptap/pm/state";
import { ReactRenderer } from "@tiptap/react";
import Suggestion, {
  type SuggestionKeyDownProps,
  type SuggestionProps,
} from "@tiptap/suggestion";
import { type Language, t as message } from "@zack/i18n";
import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import type { Translate } from "../../i18n";
import { cx } from "../../ui/cx";
import { popupSurface } from "../../ui/Menu";
import { ARTIFACT, MERMAID } from "./extensions";

/** One entry of the block menu or the link picker. */
export type PickItem = {
  id: string;
  group: string;
  title: string;
  glyph: string;
  /** A second line (snippet, handle) or the Markdown shortcut. */
  hint?: string;
  keywords?: string[];
  run: (editor: Editor, range: Range) => void;
};

export type SlashActions = {
  upload: (editor: Editor) => void;
  newSubpage: (editor: Editor) => void;
};

/** The block menu (`/` and `+`), in the order of the design. */
export function slashItems(
  actions: SlashActions,
  t: Translate,
  workspaceLanguage: () => Language,
): PickItem[] {
  const block = (editor: Editor, range: Range) =>
    editor.chain().focus().deleteRange(range);
  const basics = t("webWiki.basicBlocks");
  const stress = t("webWiki.highlightBlocks");
  const insert = t("webWiki.insertBlocks");
  const link = t("webWiki.linkBlocks");
  return [
    {
      id: "paragraph",
      group: basics,
      title: t("webWiki.text"),
      glyph: "¶",
      keywords: ["absatz", "paragraph", "text"],
      run: (e, r) => block(e, r).setParagraph().run(),
    },
    ...([1, 2, 3] as const).map(
      (level): PickItem => ({
        id: `h${level}`,
        group: basics,
        title: t("webWiki.ueberschrift", { level }),
        glyph: `H${level}`,
        hint: "#".repeat(level),
        keywords: ["heading", "titel", "überschrift", `h${level}`],
        run: (e, r) => block(e, r).setHeading({ level }).run(),
      }),
    ),
    {
      id: "bullet",
      group: basics,
      title: t("webWiki.liste"),
      glyph: "•",
      hint: "-",
      keywords: ["bullet", "aufzählung", "punkte", "list"],
      run: (e, r) => block(e, r).toggleBulletList().run(),
    },
    {
      id: "ordered",
      group: basics,
      title: t("webWiki.nummerierteListe"),
      glyph: "1.",
      hint: "1.",
      keywords: ["ordered", "zahlen", "nummer", "numbered"],
      run: (e, r) => block(e, r).toggleOrderedList().run(),
    },
    {
      id: "tasks",
      group: basics,
      title: t("webWiki.checkliste"),
      glyph: "☐",
      hint: "[ ]",
      keywords: ["todo", "aufgaben", "task", "checkbox", "check"],
      run: (e, r) => block(e, r).toggleTaskList().run(),
    },
    {
      id: "quote",
      group: basics,
      title: t("webWiki.zitat"),
      glyph: "❝",
      hint: ">",
      keywords: ["quote", "blockquote", "zitat"],
      run: (e, r) => block(e, r).setBlockquote().run(),
    },
    {
      id: "rule",
      group: basics,
      title: t("webWiki.trennlinie"),
      glyph: "—",
      hint: "---",
      keywords: ["hr", "linie", "divider", "trenner"],
      run: (e, r) => block(e, r).setHorizontalRule().run(),
    },
    {
      id: "note",
      group: stress,
      title: t("webWiki.hinweis"),
      glyph: "i",
      keywords: ["callout", "info", "note", "tipp", "kasten", "box"],
      run: (e, r) => block(e, r).setParagraph().setCallout("note").run(),
    },
    {
      id: "warning",
      group: stress,
      title: t("webWiki.warnung"),
      glyph: "!",
      keywords: ["callout", "warning", "achtung", "vorsicht", "kasten"],
      run: (e, r) => block(e, r).setParagraph().setCallout("warning").run(),
    },
    {
      id: "toggle",
      group: stress,
      title: t("webWiki.aufklappbar"),
      glyph: "▸",
      keywords: ["toggle", "details", "zuklappen", "collapse", "aufklappen"],
      run: (e, r) => block(e, r).setDetails().run(),
    },
    {
      id: "table",
      group: insert,
      title: t("webWiki.tabelle"),
      glyph: "⊞",
      keywords: ["table", "spalten", "tabelle"],
      run: (e, r) =>
        block(e, r)
          .insertTable({ rows: 3, cols: 3, withHeaderRow: true })
          .run(),
    },
    {
      id: "upload",
      group: insert,
      title: t("webWiki.bildOderDatei"),
      glyph: "↑",
      keywords: ["image", "upload", "anhang", "foto", "bild", "datei", "file"],
      run: (e, r) => {
        block(e, r).run();
        actions.upload(e);
      },
    },
    {
      id: "code",
      group: insert,
      title: t("webWiki.code"),
      glyph: "{}",
      hint: "```",
      keywords: ["codeblock", "snippet", "code"],
      run: (e, r) => block(e, r).setCodeBlock().run(),
    },
    {
      id: "diagram",
      group: insert,
      title: t("webWiki.diagramm"),
      glyph: "◇",
      keywords: ["diagramm", "flowchart", "graph", "mermaid", "diagram"],
      run: (e, r) =>
        block(e, r)
          .insertContent({
            type: "codeBlock",
            attrs: { language: MERMAID },
            content: [
              {
                type: "text",
                text: message(workspaceLanguage(), "webWiki.diagramTemplate"),
              },
            ],
          })
          .run(),
    },
    {
      id: "artifact",
      group: insert,
      title: t("webWiki.htmlArtefakt"),
      glyph: "</>",
      keywords: ["html", "artefakt", "artifact", "widget"],
      run: (e, r) =>
        block(e, r)
          .insertContent({
            type: "codeBlock",
            attrs: { language: ARTIFACT },
            content: [
              {
                type: "text", // i18n-ignore: HTML syntax for the editable example
                text: `<div style="padding:12px;border-radius:12px;background:#161a22">\n  ${message(workspaceLanguage(), "webWiki.artifactExampleText")}\n</div>`,
              },
            ],
          })
          .run(),
    },
    {
      id: "link",
      group: link,
      title: t("webWiki.seiteVerlinken"),
      glyph: "↗",
      hint: "[[",
      keywords: ["link", "seite", "verlinken", "page", "mention"],
      run: (e, r) => e.chain().focus().deleteRange(r).insertContent("[[").run(),
    },
    {
      id: "subpage",
      group: link,
      title: t("webWiki.neueUnterseite"),
      glyph: "+",
      keywords: ["unterseite", "subpage", "page", "neu", "seite"],
      run: (e, r) => {
        e.chain().focus().deleteRange(r).run();
        actions.newSubpage(e);
      },
    },
  ];
}

export function filterItems(items: PickItem[], query: string) {
  const q = query.trim().toLowerCase();
  if (!q) return items;
  return items.filter(
    (item) =>
      item.title.toLowerCase().includes(q) ||
      item.keywords?.some((keyword) => keyword.startsWith(q)),
  );
}

type ListHandle = { onKeyDown: (props: SuggestionKeyDownProps) => boolean };

/** The popup list for `/`, `[[` and `@`: grouped, arrow keys, Enter. */
const PickList = forwardRef<
  ListHandle,
  SuggestionProps<PickItem> & { label: string; empty?: string }
>(function PickList({ items, command, label, empty }, ref) {
  const [selected, setSelected] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new result list starts at the top
  useEffect(() => setSelected(0), [items]);
  useEffect(() => {
    list.current
      ?.querySelector(`[data-index="${selected}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  useImperativeHandle(ref, () => ({
    onKeyDown: ({ event }) => {
      if (!items.length) return false;
      if (event.key === "ArrowDown") {
        setSelected((selected + 1) % items.length);
        return true;
      }
      if (event.key === "ArrowUp") {
        setSelected((selected + items.length - 1) % items.length);
        return true;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        const item = items[selected];
        if (item) command(item);
        return true;
      }
      return false;
    },
  }));
  if (!items.length)
    return empty ? (
      <div
        className={cx(
          popupSurface,
          "z-50 w-72 px-3 py-2.5 text-meta text-text-3",
        )}
      >
        {empty}
      </div>
    ) : null;
  return (
    <div
      ref={list}
      role="listbox"
      aria-label={label}
      className={cx(
        popupSurface,
        "z-50 max-h-[min(360px,50vh)] w-72 overflow-y-auto p-1",
      )}
    >
      {items.map((item, index) => (
        <div key={`${item.group}-${item.id}`}>
          {item.group !== items[index - 1]?.group && (
            <p className="px-2 pt-2 pb-1 text-eyebrow font-semibold text-text-3">
              {item.group}
            </p>
          )}
          <button
            type="button"
            role="option"
            aria-selected={index === selected}
            data-index={index}
            onMouseEnter={() => setSelected(index)}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => command(item)}
            className="flex min-h-10 w-full items-center gap-2.5 rounded-[10px] px-2 py-1 text-left text-[14px] font-medium text-text outline-none aria-selected:bg-fill-3 pointer-coarse:min-h-11"
          >
            <span
              aria-hidden="true"
              className="flex h-6 w-7 shrink-0 items-center justify-center rounded-key bg-fill-2 font-mono text-[11px] font-normal text-text-2"
            >
              {item.glyph}
            </span>
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="truncate">{item.title}</span>
              {item.hint && item.hint.length > 4 && (
                <span className="truncate text-[12px] font-normal text-text-3">
                  {item.hint}
                </span>
              )}
            </span>
            {item.hint && item.hint.length <= 4 && (
              <span className="font-mono text-[11px] text-text-3 pointer-coarse:hidden">
                {item.hint}
              </span>
            )}
          </button>
        </div>
      ))}
    </div>
  );
});

function popup(label: string, empty?: string) {
  return () => {
    let component:
      | ReactRenderer<
          ListHandle,
          SuggestionProps<PickItem> & { label: string; empty?: string }
        >
      | undefined;
    let unmount: (() => void) | undefined;
    return {
      onStart: (props: SuggestionProps<PickItem>) => {
        component = new ReactRenderer(PickList, {
          props: { ...props, label, empty },
          editor: props.editor,
        });
        unmount = props.mount(component.element as HTMLElement);
      },
      onUpdate: (props: SuggestionProps<PickItem>) =>
        component?.updateProps({ ...props, label, empty }),
      onKeyDown: (props: SuggestionKeyDownProps) => {
        if (props.event.key === "Escape") return false;
        return component?.ref?.onKeyDown(props) ?? false;
      },
      onExit: () => {
        unmount?.();
        component?.destroy();
      },
    };
  };
}

/** `/` at the start of a word opens the block menu (not inside code). */
export function SlashCommand(
  actions: SlashActions,
  t: Translate,
  workspaceLanguage: () => Language,
) {
  const items = slashItems(actions, t, workspaceLanguage);
  return Extension.create({
    name: "slashCommand",
    addProseMirrorPlugins() {
      return [
        Suggestion<PickItem>({
          pluginKey: new PluginKey("wikiSlash"),
          editor: this.editor,
          char: "/",
          allowedPrefixes: [" ", " "],
          allow: ({ state }) => !state.selection.$from.parent.type.spec.code,
          items: ({ query }) => filterItems(items, query),
          command: ({ editor, range, props }) => props.run(editor, range),
          render: popup(t("webWiki.blocks")),
        }),
      ];
    },
  });
}

/**
 * `[[` or `@` opens the link picker: pages, tasks, projects and people,
 * looked up by `lookup`; Enter inserts the link (a person as `@handle`).
 */
export function LinkPicker(
  lookup: (query: string) => Promise<PickItem[]>,
  t: Translate,
) {
  const plugin = (char: string, key: string, editor: Editor) =>
    Suggestion<PickItem>({
      pluginKey: new PluginKey(key),
      editor,
      char,
      allowSpaces: char === "[[",
      allowedPrefixes: char === "@" ? [" ", " ", "("] : null,
      allow: ({ state }) => !state.selection.$from.parent.type.spec.code,
      items: ({ query }) => lookup(query.replace(/\]+$/, "")),
      command: ({ editor: e, range, props }) => props.run(e, range),
      render: popup(
        t("webWiki.linkBlocks"),
        t("webWiki.nichtsGefundenTippeWeiter"),
      ),
    });
  return Extension.create({
    name: "wikiLinkPicker",
    addProseMirrorPlugins() {
      return [
        plugin("[[", "wikiLinkPicker", this.editor),
        plugin("@", "wikiMention", this.editor),
      ];
    },
  });
}
