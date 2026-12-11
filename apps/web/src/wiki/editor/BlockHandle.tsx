import type { Editor } from "@tiptap/core";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import { useEditorState } from "@tiptap/react";
import { type RefObject, useEffect, useRef, useState } from "react";
import { useT } from "../../i18n";
import { cx } from "../../ui/cx";
import { IconPlus, IconTrash } from "../../ui/icons";
import { Menu } from "../../ui/Menu";
import { Tooltip } from "../../ui/Tooltip";
import { blockTypes } from "./blocks";

type Block = { pos: number; top: number; height: number; dom: HTMLElement };

/** The top-level block at a position of the document. */
function blockAt(
  editor: Editor,
  pos: number,
  frame: HTMLElement,
): Block | null {
  const { doc } = editor.state;
  const $pos = doc.resolve(Math.min(pos, doc.content.size));
  if ($pos.depth === 0) {
    const node = doc.nodeAt(pos);
    if (!node) return null;
    return measure(editor, pos, frame);
  }
  return measure(editor, $pos.before(1), frame);
}

function measure(
  editor: Editor,
  pos: number,
  frame: HTMLElement,
): Block | null {
  const dom = editor.view.nodeDOM(pos);
  if (!(dom instanceof HTMLElement)) return null;
  const box = dom.getBoundingClientRect();
  const origin = frame.getBoundingClientRect();
  // Align with the first line, not the middle of a tall block.
  const line = parseFloat(getComputedStyle(dom).lineHeight) || 26;
  return {
    pos,
    top: box.top - origin.top + Math.min(box.height, line) / 2,
    height: box.height,
    dom,
  };
}

/**
 * The handle in the left margin of the block under the pointer (and of the
 * current empty line): `+` adds a block below and opens the block menu,
 * `⠿` drags the block, a click on `⠿` opens Umwandeln in, Duplizieren,
 * Löschen. Hidden on touch screens (the phone bar has `+`).
 */
export function BlockHandle({
  editor,
  frame,
}: {
  editor: Editor;
  frame: RefObject<HTMLDivElement | null>;
}) {
  const t = useT();
  const [hovered, setHovered] = useState<Block | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const dragging = useRef(false);

  // The cursor's block, when it is an empty paragraph: the visible "+".
  const emptyLine = useEditorState({
    editor,
    selector: ({ editor: e }) => {
      const { selection } = e.state;
      if (!e.isFocused || !selection.empty) return null;
      const { $from } = selection;
      if ($from.depth !== 1) return null;
      const parent = $from.parent;
      return parent.type.name === "paragraph" && parent.content.size === 0
        ? $from.before(1)
        : null;
    },
  });

  useEffect(() => {
    const box = frame.current;
    if (!box) return;
    const onMove = (event: PointerEvent) => {
      if (event.pointerType !== "mouse" || dragging.current || menuOpen) return;
      const target = event.target as HTMLElement;
      if (target.closest("[data-block-handle]")) return;
      const content = editor.view.dom.getBoundingClientRect();
      // Probe inside the text column at the pointer's height, so the
      // margin left of the text counts as the block too.
      const found = editor.view.posAtCoords({
        left: content.left + 24,
        top: event.clientY,
      });
      if (!found) return setHovered(null);
      const block = blockAt(
        editor,
        found.inside >= 0 ? found.inside : found.pos,
        box,
      );
      setHovered((previous) =>
        previous?.pos === block?.pos && previous?.top === block?.top
          ? previous
          : block,
      );
    };
    const onLeave = () => {
      if (!menuOpen && !dragging.current) setHovered(null);
    };
    box.addEventListener("pointermove", onMove);
    box.addEventListener("pointerleave", onLeave);
    return () => {
      box.removeEventListener("pointermove", onMove);
      box.removeEventListener("pointerleave", onLeave);
    };
  }, [editor, frame, menuOpen]);

  // Content changes move blocks: measure again.
  useEffect(() => {
    const clear = () => !menuOpen && setHovered(null);
    editor.on("update", clear);
    return () => {
      editor.off("update", clear);
    };
  }, [editor, menuOpen]);

  const box = frame.current;
  const block =
    hovered ??
    (emptyLine !== null && box ? measure(editor, emptyLine, box) : null);
  if (!block || !editor.isEditable) return null;
  const node = editor.state.doc.nodeAt(block.pos);
  if (!node) return null;

  const addBelow = () => {
    const after = block.pos + node.nodeSize;
    const empty = node.type.name === "paragraph" && node.content.size === 0;
    const chain = editor.chain();
    if (empty) chain.focus(block.pos + 1);
    else chain.insertContentAt(after, { type: "paragraph" }).focus(after + 1);
    chain.insertContent("/").run();
  };

  const select = () => {
    const { state } = editor;
    editor.view.dispatch(
      state.tr.setSelection(NodeSelection.create(state.doc, block.pos)),
    );
  };

  const onDragStart = (event: React.DragEvent) => {
    const { view } = editor;
    dragging.current = true;
    select();
    const selection = view.state.selection as NodeSelection;
    const slice = selection.content();
    const { dom, text } = view.serializeForClipboard(slice);
    event.dataTransfer.clearData();
    event.dataTransfer.setData("text/html", dom.innerHTML);
    event.dataTransfer.setData("text/plain", text);
    event.dataTransfer.effectAllowed = "copyMove";
    event.dataTransfer.setDragImage(block.dom, 0, 0);
    view.dragging = { slice, move: true };
  };
  const onDragEnd = () => {
    dragging.current = false;
    editor.view.dragging = null;
    setHovered(null);
  };

  const inBlock = () => {
    const { state } = editor;
    editor.view.dispatch(
      state.tr.setSelection(
        TextSelection.create(
          state.doc,
          Math.min(block.pos + 1, state.doc.content.size),
        ),
      ),
    );
    return editor.chain().focus();
  };

  return (
    <div
      data-block-handle
      className="wiki-handle absolute left-0 z-[2] flex -translate-y-1/2 items-center gap-0.5 select-none pointer-coarse:hidden"
      style={{ top: block.top }}
    >
      <Tooltip content={t("webWiki.blockEinfuegen")} side="left">
        <button
          type="button"
          aria-label={t("webWiki.blockDarunterEinfuegen")}
          onMouseDown={(event) => event.preventDefault()}
          onClick={addBelow}
          className="press flex size-6 items-center justify-center rounded-[7px] text-text-3 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid"
        >
          <IconPlus size={15} />
        </button>
      </Tooltip>
      <Menu
        label={t("webWiki.block")}
        align="start"
        onOpenChange={setMenuOpen}
        trigger={
          <button
            type="button"
            aria-label={t("webWiki.blockVerschiebenOderAendern")}
            title={t("webWiki.ziehenZumVerschiebenKlicken")}
            draggable
            onDragStart={onDragStart}
            onDragEnd={onDragEnd}
            onMouseDown={() => select()}
            className={cx(
              "press flex h-6 w-[18px] cursor-grab items-center justify-center rounded-[7px] text-[13px] leading-none text-text-3 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid active:cursor-grabbing",
            )}
          >
            ⠿
          </button>
        }
        items={[
          ...blockTypes
            .filter((type) => node.isTextblock || type.id === "paragraph")
            .map((type) => ({
              label: t("webWiki.in", { label: type.label(t) }),
              icon: (
                <span className="w-5 text-center font-mono text-[11px] text-text-3">
                  {type.glyph}
                </span>
              ),
              onSelect: () => type.apply(inBlock()).run(),
            })),
          "separator" as const,
          {
            label: t("webWiki.duplizieren"),
            onSelect: () =>
              editor
                .chain()
                .insertContentAt(block.pos + node.nodeSize, node.toJSON())
                .focus()
                .run(),
          },
          {
            label: t("webWiki.loeschen"),
            icon: <IconTrash size={14} />,
            tone: "danger" as const,
            onSelect: () =>
              editor
                .chain()
                .deleteRange({ from: block.pos, to: block.pos + node.nodeSize })
                .focus()
                .run(),
          },
        ]}
      />
    </div>
  );
}
