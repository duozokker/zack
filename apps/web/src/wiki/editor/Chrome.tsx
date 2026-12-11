import type { Editor } from "@tiptap/core";
import { PluginKey } from "@tiptap/pm/state";
import { useEditorState } from "@tiptap/react";
import { BubbleMenu } from "@tiptap/react/menus";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useT } from "../../i18n";
import { useMac } from "../../keyboard/registry";
import { cx } from "../../ui/cx";
import { IconClose, IconLink, IconPlus, IconTrash } from "../../ui/icons";
import { Kbd } from "../../ui/Kbd";
import { Tooltip } from "../../ui/Tooltip";
import { useSections } from "../DocTree";
import { matchesTitle } from "../model";
import { blockTypes, currentBlock, keyCaps } from "./blocks";
import { allowedHref } from "./nodes";

const bar =
  "glass-float flex items-center gap-0.5 rounded-[14px] bg-popover p-1 shadow-[0_10px_30px_rgb(0_0_10/0.45)]";
const tool =
  "press flex h-8 min-w-8 items-center justify-center rounded-[9px] px-1.5 text-[14px] font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid aria-pressed:bg-fill-3 aria-pressed:text-text pointer-coarse:h-10 pointer-coarse:min-w-10";

const selectionKey = new PluginKey("wikiSelection");
const linkEditorKey = new PluginKey("wikiLinkEditor");

/** Keeps the editor's selection when a toolbar button is pressed. */
const keepSelection = (event: React.MouseEvent) => event.preventDefault();

function Tool({
  label,
  keys,
  pressed,
  onClick,
  children,
}: {
  label: string;
  keys?: string;
  pressed?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  const mac = useMac();
  return (
    <Tooltip
      content={
        <>
          {label}
          {keys && <Kbd keys={keyCaps(keys, mac)} />}
        </>
      }
    >
      <button
        type="button"
        aria-label={label}
        aria-pressed={pressed}
        onMouseDown={keepSelection}
        onClick={onClick}
        className={tool}
      >
        {children}
      </button>
    </Tooltip>
  );
}

export type Marks = {
  bold: boolean;
  italic: boolean;
  strike: boolean;
  code: boolean;
  highlight: boolean;
  link: boolean;
  block: string;
};

function useMarks(editor: Editor): Marks {
  return useEditorState({
    editor,
    selector: ({ editor: e }) => ({
      bold: e.isActive("bold"),
      italic: e.isActive("italic"),
      strike: e.isActive("strike"),
      code: e.isActive("code"),
      highlight: e.isActive("highlight"),
      link: e.isActive("link"),
      block: currentBlock(e).id,
    }),
  });
}

/** Bold, italic … as buttons; shared by the selection toolbar and the phone bar. */
function MarkTools({
  editor,
  marks,
  onLink,
}: {
  editor: Editor;
  marks: Marks;
  onLink: () => void;
}) {
  const t = useT();
  const run = (command: (e: Editor) => void) => () => command(editor);
  return (
    <>
      <Tool
        label={t("webWiki.fett")}
        keys="Mod-b"
        pressed={marks.bold}
        onClick={run((e) => e.chain().focus().toggleBold().run())}
      >
        <span className="font-semibold">B</span>
      </Tool>
      <Tool
        label={t("webWiki.kursiv")}
        keys="Mod-i"
        pressed={marks.italic}
        onClick={run((e) => e.chain().focus().toggleItalic().run())}
      >
        <span className="italic">I</span>
      </Tool>
      <Tool
        label={t("webWiki.durchgestrichen")}
        keys="Mod-Shift-s"
        pressed={marks.strike}
        onClick={run((e) => e.chain().focus().toggleStrike().run())}
      >
        <span className="line-through">S</span>
      </Tool>
      <Tool
        label={t("webWiki.code")}
        keys="Mod-e"
        pressed={marks.code}
        onClick={run((e) => e.chain().focus().toggleCode().run())}
      >
        <span className="font-mono text-[12.5px]">{"</>"}</span>
      </Tool>
      <Tool
        label={t("webWiki.markieren")}
        keys="Mod-Shift-h"
        pressed={marks.highlight}
        onClick={run((e) => e.chain().focus().toggleHighlight().run())}
      >
        <span className="rounded-[3px] bg-bernstein/30 px-1 text-text">A</span>
      </Tool>
      <Tool
        label={t("webWiki.link")}
        keys="Mod-k"
        pressed={marks.link}
        onClick={onLink}
      >
        <IconLink size={15} />
      </Tool>
    </>
  );
}

/** "Text ▾": opens the block types as a row inside the same bar. */
function TurnInto({
  block,
  open,
  onToggle,
}: {
  block: string;
  open: boolean;
  onToggle: () => void;
}) {
  const t = useT();
  const current = blockTypes.find((type) => type.id === block) ?? blockTypes[0];
  return (
    <Tooltip content={t("webWiki.umwandelnIn")}>
      <button
        type="button"
        aria-label={t("webWiki.umwandelnInJetzt", { label: current.label(t) })}
        aria-expanded={open}
        onMouseDown={keepSelection}
        onClick={onToggle}
        className={cx(tool, "gap-1 px-2.5")}
      >
        <span className="max-w-[120px] truncate">{current.label(t)}</span>
        <span aria-hidden="true" className="text-[10px] text-text-3">
          ▾
        </span>
      </button>
    </Tooltip>
  );
}

/** The block types as one row of buttons, each with its shortcut. */
function BlockRow({
  editor,
  block,
  onDone,
}: {
  editor: Editor;
  block: string;
  onDone: () => void;
}) {
  const t = useT();
  const mac = useMac();
  return (
    <div
      role="toolbar"
      aria-label={t("webWiki.umwandelnIn")}
      className={cx(
        bar,
        "no-scrollbar max-w-[calc(100vw-24px)] overflow-x-auto",
      )}
    >
      {blockTypes.map((type) => (
        <Tooltip
          key={type.id}
          content={
            <>
              {type.label(t)}
              {type.keys && <Kbd keys={keyCaps(type.keys, mac)} />}
            </>
          }
        >
          <button
            type="button"
            aria-label={type.label(t)}
            aria-pressed={type.id === block}
            onMouseDown={keepSelection}
            onClick={() => {
              type.apply(editor.chain().focus()).run();
              onDone();
            }}
            className={cx(tool, "shrink-0 font-mono text-[12.5px]")}
          >
            {type.glyph}
          </button>
        </Tooltip>
      ))}
    </div>
  );
}

const coarse = () =>
  typeof window !== "undefined" &&
  window.matchMedia("(pointer: coarse)").matches;

/**
 * The Formatleiste above a text selection: Umwandeln in …, Fett, Kursiv,
 * Durchgestrichen, Code, Markieren, Link. On touch screens the phone bar
 * takes its place.
 */
export function SelectionToolbar({
  editor,
  onLink,
  hidden,
}: {
  editor: Editor;
  onLink: () => void;
  hidden: boolean;
}) {
  const t = useT();
  const marks = useMarks(editor);
  const [types, setTypes] = useState(false);
  // Hidden menus leave the page: start fresh (no tooltip left behind).
  const [round, setRound] = useState(0);
  return (
    <BubbleMenu
      editor={editor}
      pluginKey={selectionKey}
      updateDelay={60}
      options={{
        placement: "top",
        offset: 10,
        flip: true,
        shift: { padding: 8 },
        onHide: () => {
          setTypes(false);
          setRound((n) => n + 1);
        },
      }}
      shouldShow={({ editor: e, state, from, to }) => {
        if (hidden || !e.isEditable || !e.isFocused || from === to)
          return false;
        if (coarse()) return false;
        const { selection } = state;
        if ("node" in selection) return false;
        if (e.isActive("codeBlock") || e.isActive("rawBlock")) return false;
        return state.doc.textBetween(from, to, " ").trim().length > 0;
      }}
    >
      <div key={round} className="flex flex-col items-start gap-1">
        {types && (
          <BlockRow
            editor={editor}
            block={marks.block}
            onDone={() => setTypes(false)}
          />
        )}
        <div
          role="toolbar"
          aria-label={t("webWiki.formatleiste")}
          className={bar}
        >
          <TurnInto
            block={marks.block}
            open={types}
            onToggle={() => setTypes(!types)}
          />
          <span aria-hidden="true" className="mx-0.5 h-5 w-px bg-line-strong" />
          <MarkTools editor={editor} marks={marks} onLink={onLink} />
        </div>
      </div>
    </BubbleMenu>
  );
}

const looksLikeUrl = (value: string) =>
  /^(https?:\/\/|mailto:|\/|#)/i.test(value) ||
  /^[\w-]+(\.[\w-]+)+(\/\S*)?$/.test(value);

/**
 * ⌘K: a field over the selection that takes a web address or finds a page.
 * Enter links the selection (or inserts the page title as a link).
 */
export function LinkEditor({
  editor,
  open,
  onClose,
}: {
  editor: Editor;
  open: boolean;
  onClose: () => void;
}) {
  const t = useT();
  const { docs } = useSections();
  const [value, setValue] = useState("");
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const existing = open
    ? (editor.getAttributes("link").href as string | undefined)
    : undefined;

  // The field opens from outside the editor (⌘K, a button): tell the menu.
  useEffect(() => {
    if (editor.isDestroyed) return;
    const tr = editor.state.tr.setMeta(linkEditorKey, open ? "show" : "hide");
    if (open) tr.setMeta(selectionKey, "hide");
    editor.view.dispatch(tr);
  }, [editor, open]);

  useEffect(() => {
    if (!open) return;
    setValue(existing ?? "");
    setSelected(0);
    requestAnimationFrame(() => input.current?.select());
  }, [open, existing]);

  const pages = useMemo(() => {
    const query = value.trim();
    if (!query || looksLikeUrl(query)) return [];
    return docs.filter((doc) => matchesTitle(doc.title, query)).slice(0, 6);
  }, [docs, value]);

  const apply = (href: string, text?: string) => {
    const chain = editor.chain().focus();
    if (editor.state.selection.empty && !editor.isActive("link")) {
      chain
        .insertContent({
          type: "text",
          text: text ?? href,
          marks: [{ type: "link", attrs: { href } }],
        })
        .run();
    } else chain.extendMarkRange("link").setLink({ href }).run();
    onClose();
  };
  const submit = () => {
    const page = pages[selected];
    if (page) return apply(`/wiki/${page.slug}`, page.title);
    const url = value.trim();
    if (!url) {
      editor.chain().focus().extendMarkRange("link").unsetLink().run();
      return onClose();
    }
    apply(
      /^[\w-]+(\.[\w-]+)+/.test(url) && !/^\w+:/.test(url)
        ? `https://${url}`
        : url,
    );
  };

  return (
    <BubbleMenu
      editor={editor}
      pluginKey={linkEditorKey}
      options={{
        placement: "bottom-start",
        offset: 8,
        flip: true,
        shift: { padding: 8 },
      }}
      shouldShow={() => open}
    >
      <div
        className={cx(
          bar,
          "w-[min(360px,calc(100vw-24px))] flex-col items-stretch gap-1 p-1.5",
        )}
      >
        <div className="flex items-center gap-1">
          <input
            ref={input}
            value={value}
            onChange={(event) => {
              setValue(event.target.value);
              setSelected(0);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                submit();
              } else if (event.key === "Escape") {
                event.preventDefault();
                editor.commands.focus();
                onClose();
              } else if (event.key === "ArrowDown" && pages.length) {
                event.preventDefault();
                setSelected((i) => Math.min(pages.length - 1, i + 1));
              } else if (event.key === "ArrowUp" && pages.length) {
                event.preventDefault();
                setSelected((i) => Math.max(0, i - 1));
              }
            }}
            placeholder={t("webWiki.adresseEinfuegenOderSeite")}
            aria-label={t("webWiki.linkAdresseOderSeite")}
            className="well h-9 min-w-0 flex-1 rounded-[10px] px-3 text-meta text-text outline-none placeholder:text-text-3 pointer-coarse:h-11 pointer-coarse:text-base"
          />
          {existing && (
            <Tooltip content={t("webWiki.linkEntfernen")}>
              <button
                type="button"
                aria-label={t("webWiki.linkEntfernen")}
                onClick={() => {
                  editor
                    .chain()
                    .focus()
                    .extendMarkRange("link")
                    .unsetLink()
                    .run();
                  onClose();
                }}
                className={tool}
              >
                <IconClose size={14} />
              </button>
            </Tooltip>
          )}
        </div>
        {pages.length > 0 && (
          <div
            role="listbox"
            aria-label={t("webWiki.seiten")}
            className="flex flex-col gap-px"
          >
            {pages.map((page, index) => (
              <button
                key={page.id}
                type="button"
                role="option"
                aria-selected={index === selected}
                onMouseEnter={() => setSelected(index)}
                onMouseDown={keepSelection}
                onClick={() => apply(`/wiki/${page.slug}`, page.title)}
                className="flex h-8 items-center rounded-[8px] px-2.5 text-left text-[13.5px] font-medium text-text-2 outline-none aria-selected:bg-fill-3 aria-selected:text-text pointer-coarse:h-10"
              >
                <span className="truncate">{page.title}</span>
              </button>
            ))}
          </div>
        )}
        <p className="px-1 text-[11.5px] text-text-3">
          {t("webWiki.enterVerlinktEscSchliesst")}
        </p>
      </div>
    </BubbleMenu>
  );
}

/** With the cursor in a link: where it goes, Öffnen, Bearbeiten, Entfernen. */
export function LinkBar({
  editor,
  hidden,
  onEdit,
  onOpen,
}: {
  editor: Editor;
  hidden: boolean;
  onEdit: () => void;
  onOpen: (href: string) => void;
}) {
  const t = useT();
  const href = useEditorState({
    editor,
    selector: ({ editor: e }) =>
      e.isActive("link") ? (e.getAttributes("link").href as string) : null,
  });
  return (
    <BubbleMenu
      editor={editor}
      pluginKey="wikiLinkBar"
      options={{
        placement: "bottom-start",
        offset: 6,
        flip: true,
        shift: { padding: 8 },
      }}
      shouldShow={({ editor: e, from, to }) =>
        !hidden &&
        e.isEditable &&
        e.isFocused &&
        from === to &&
        e.isActive("link")
      }
    >
      <div className={cx(bar, "max-w-[min(420px,calc(100vw-24px))]")}>
        <span className="min-w-0 truncate px-2 font-mono text-[12px] text-text-2">
          {href}
        </span>
        {allowedHref(href) && (
          <button
            type="button"
            onMouseDown={keepSelection}
            onClick={() => onOpen(href)}
            className={cx(tool, "px-2.5")}
          >
            {t("webWiki.oeffnen")}
          </button>
        )}
        <button
          type="button"
          onMouseDown={keepSelection}
          onClick={onEdit}
          className={cx(tool, "px-2.5")}
        >
          {t("webWiki.bearbeiten")}
        </button>
        <button
          type="button"
          onMouseDown={keepSelection}
          onClick={() =>
            editor.chain().focus().extendMarkRange("link").unsetLink().run()
          }
          className={cx(tool, "px-2.5")}
        >
          {t("webWiki.entfernen")}
        </button>
      </div>
    </BubbleMenu>
  );
}

/**
 * Cursor in a table: add or remove rows and columns, switch the header row,
 * delete the table. Sits at the table's top right, so the heading above
 * stays readable.
 */
export function TableBar({ editor }: { editor: Editor }) {
  const t = useT();
  const c = () => editor.chain().focus();
  const [round, setRound] = useState(0);
  const button = (
    label: string,
    text: ReactNode,
    command: () => void,
    danger?: boolean,
  ) => (
    <button
      key={label}
      type="button"
      aria-label={label}
      title={label}
      onMouseDown={keepSelection}
      onClick={command}
      className={cx(
        tool,
        "shrink-0 px-2 text-[13px] whitespace-nowrap",
        danger && "text-glut-ink",
      )}
    >
      {text}
    </button>
  );
  const label = (text: string) => (
    <span
      aria-hidden="true"
      className="shrink-0 pr-0.5 pl-2 text-[12.5px] font-semibold text-text-3"
    >
      {text}
    </span>
  );
  const divider = (key: string) => (
    <span
      key={key}
      aria-hidden="true"
      className="mx-1 h-5 w-px shrink-0 bg-line-strong"
    />
  );
  return (
    <BubbleMenu
      editor={editor}
      pluginKey="wikiTable"
      updateDelay={0}
      options={{
        placement: "top-end",
        offset: 8,
        flip: false,
        shift: { padding: 8 },
        onHide: () => setRound((n) => n + 1),
      }}
      shouldShow={({ editor: e, from, to }) =>
        e.isEditable &&
        e.isFocused &&
        e.isActive("table") &&
        (from === to || !coarse())
      }
      getReferencedVirtualElement={() => {
        const { view, state } = editor;
        const dom = view.domAtPos(state.selection.from).node as HTMLElement;
        const table = (dom.nodeType === 1 ? dom : dom.parentElement)?.closest(
          ".tableWrapper, table",
        );
        if (!table) return null;
        return { getBoundingClientRect: () => table.getBoundingClientRect() };
      }}
    >
      <div
        key={round}
        role="toolbar"
        aria-label={t("webWiki.tabelle")}
        className={cx(
          bar,
          "no-scrollbar max-w-[calc(100vw-24px)] overflow-x-auto",
        )}
      >
        {label(t("webWiki.row"))}
        {button(
          t("webWiki.zeileDarueberEinfuegen"),
          t("webWiki.tableAbove"),
          () => c().addRowBefore().run(),
        )}
        {button(
          t("webWiki.zeileDarunterEinfuegen"),
          t("webWiki.tableBelow"),
          () => c().addRowAfter().run(),
        )}
        {button(t("webWiki.zeileLoeschen"), t("webWiki.deleteLowercase"), () =>
          c().deleteRow().run(),
        )}
        {divider("rows")}
        {label(t("webWiki.column"))}
        {button(t("webWiki.spalteLinksEinfuegen"), t("webWiki.tableLeft"), () =>
          c().addColumnBefore().run(),
        )}
        {button(
          t("webWiki.spalteRechtsEinfuegen"),
          t("webWiki.tableRight"),
          () => c().addColumnAfter().run(),
        )}
        {button(t("webWiki.spalteLoeschen"), t("webWiki.deleteLowercase"), () =>
          c().deleteColumn().run(),
        )}
        {divider("columns")}
        {button(
          t("webWiki.kopfzeileEinOderAus"),
          t("webWiki.tableHeader"),
          () => c().toggleHeaderRow().run(),
        )}
        {button(
          t("webWiki.tabelleLoeschen"),
          <IconTrash size={14} />,
          () => c().deleteTable().run(),
          true,
        )}
      </div>
    </BubbleMenu>
  );
}

/**
 * Phones: the Formatleiste sits on the keyboard while the text has focus.
 * `+` opens the block menu; block types open as a second row.
 */
export function PhoneBar({
  editor,
  visible,
  onLink,
}: {
  editor: Editor;
  visible: boolean;
  onLink: () => void;
}) {
  const t = useT();
  const marks = useMarks(editor);
  const [types, setTypes] = useState(false);
  if (!visible) return null;
  const c = () => editor.chain().focus();
  // On the body: the page column may be a containing block for `fixed`.
  return createPortal(
    <div
      role="toolbar"
      aria-label={t("webWiki.formatleiste")}
      className="fixed inset-x-2 bottom-[max(calc(var(--keyboard)+8px),var(--dock))] z-40 flex flex-col gap-1 md:hidden"
    >
      {types && (
        <div className={cx(bar, "no-scrollbar overflow-x-auto")}>
          {blockTypes.map((type) => (
            <button
              key={type.id}
              type="button"
              aria-pressed={type.id === marks.block}
              onMouseDown={keepSelection}
              onClick={() => {
                type.apply(c()).run();
                setTypes(false);
              }}
              className={cx(tool, "shrink-0 px-2.5 whitespace-nowrap")}
            >
              {type.label(t)}
            </button>
          ))}
        </div>
      )}
      <div className={cx(bar, "no-scrollbar overflow-x-auto")}>
        <button
          type="button"
          aria-label={t("webWiki.blockEinfuegen")}
          onMouseDown={keepSelection}
          onClick={() => c().insertContent("/").run()}
          className={cx(tool, "shrink-0")}
        >
          <IconPlus size={16} />
        </button>
        <button
          type="button"
          aria-expanded={types}
          aria-label={t("webWiki.umwandelnIn")}
          onMouseDown={keepSelection}
          onClick={() => setTypes(!types)}
          className={cx(tool, "shrink-0 px-2.5")}
        >
          {t("webWiki.aa")}
        </button>
        <MarkTools editor={editor} marks={marks} onLink={onLink} />
        <button
          type="button"
          aria-label={t("webWiki.liste")}
          onMouseDown={keepSelection}
          onClick={() => c().toggleBulletList().run()}
          className={cx(tool, "shrink-0")}
        >
          •
        </button>
        <button
          type="button"
          aria-label={t("webWiki.checkliste")}
          onMouseDown={keepSelection}
          onClick={() => c().toggleTaskList().run()}
          className={cx(tool, "shrink-0")}
        >
          ☐
        </button>
        <button
          type="button"
          aria-label={t("webWiki.einruecken")}
          onMouseDown={keepSelection}
          onClick={() =>
            c()
              .sinkListItem(
                editor.isActive("taskItem") ? "taskItem" : "listItem",
              )
              .run()
          }
          className={cx(tool, "shrink-0")}
        >
          →
        </button>
        <button
          type="button"
          aria-label={t("webWiki.ausruecken")}
          onMouseDown={keepSelection}
          onClick={() =>
            c()
              .liftListItem(
                editor.isActive("taskItem") ? "taskItem" : "listItem",
              )
              .run()
          }
          className={cx(tool, "shrink-0")}
        >
          ←
        </button>
        <button
          type="button"
          aria-label={t("webWiki.tastaturAusblenden")}
          onMouseDown={keepSelection}
          onClick={() => editor.commands.blur()}
          className={cx(tool, "ml-auto shrink-0")}
        >
          <IconClose size={14} />
        </button>
      </div>
    </div>,
    document.body,
  );
}
