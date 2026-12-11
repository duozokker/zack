import {
  NodeViewContent,
  type NodeViewProps,
  NodeViewWrapper,
  ReactNodeViewRenderer,
} from "@tiptap/react";
import { useRef, useState } from "react";
import { useT } from "../../i18n";
import { cx } from "../../ui/cx";
import { Menu } from "../../ui/Menu";
import {
  allowedHref,
  attachmentSrc,
  CALLOUT_KINDS,
  Callout,
  type CalloutKind,
  calloutGlyph,
  calloutLabels,
  WikiImage,
} from "./nodes";

/**
 * A callout: the glyph switches the kind (Hinweis, Tipp, Wichtig, Warnung,
 * Achtung); the body is normal text.
 */
function CalloutView({ node, updateAttributes, editor }: NodeViewProps) {
  const t = useT();
  const kind = node.attrs.kind as CalloutKind;
  return (
    <NodeViewWrapper
      as="aside"
      data-type="callout"
      data-kind={kind}
      className="wiki-callout"
    >
      <span contentEditable={false} className="wiki-callout-mark select-none">
        {editor.isEditable ? (
          <Menu
            label={t("webWiki.artAendern", { value: t(calloutLabels[kind]) })}
            align="start"
            trigger={
              <button type="button" className="wiki-callout-glyph press">
                {calloutGlyph[kind]}
              </button>
            }
            items={CALLOUT_KINDS.map((option) => ({
              label: t(calloutLabels[option]),
              disabled: option === kind,
              onSelect: () => updateAttributes({ kind: option }),
            }))}
          />
        ) : (
          <span className="wiki-callout-glyph">{calloutGlyph[kind]}</span>
        )}
      </span>
      <NodeViewContent className="wiki-callout-body" />
    </NodeViewWrapper>
  );
}

const MIN_WIDTH = 120;

/**
 * An image with its caption below (the alt text in Markdown) and a handle
 * at its right edge to set the width (kept as `"=480"` in Markdown).
 */
function ImageView({
  node,
  updateAttributes,
  selected,
  editor,
}: NodeViewProps) {
  const t = useT();
  const frame = useRef<HTMLDivElement>(null);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const width = dragWidth ?? (node.attrs.width as number | null);
  const editable = editor.isEditable;
  const src = node.attrs.src as string | null;

  const startResize = (event: React.PointerEvent<HTMLButtonElement>) => {
    const box = frame.current;
    if (!box) return;
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const startWidth = box.getBoundingClientRect().width;
    const max = box.parentElement?.getBoundingClientRect().width ?? startWidth;
    let next = startWidth;
    const move = (e: PointerEvent) => {
      next = Math.round(
        Math.min(max, Math.max(MIN_WIDTH, startWidth + e.clientX - startX)),
      );
      setDragWidth(next);
    };
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      setDragWidth(null);
      // Kept even at the column edge: without a width an image shows at its
      // own size, and the CSS caps any width at the column.
      updateAttributes({ width: next });
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  };

  return (
    <NodeViewWrapper as="figure" className="wiki-figure" data-drag-handle>
      {!attachmentSrc(src) ? (
        // Images from elsewhere do not load by themselves (see attachmentSrc).
        <a
          className="wiki-image-external"
          href={allowedHref(src) ? src : undefined}
          target="_blank"
          rel="noopener noreferrer nofollow"
          contentEditable={false}
        >
          {t("webWiki.externesBild2")} {src}
        </a>
      ) : (
        <div
          ref={frame}
          className={cx(
            "wiki-image-frame",
            width !== null && "is-sized",
            selected && "is-selected",
          )}
          style={width ? { width } : undefined}
        >
          <img
            src={src}
            alt={node.attrs.alt ?? ""}
            title={node.attrs.title ?? undefined}
            draggable={false}
            loading="lazy"
          />
          {editable && (
            <button
              type="button"
              aria-label={t("webWiki.bildbreiteAendernZiehen")}
              title={t("webWiki.breiteAendern")}
              contentEditable={false}
              onPointerDown={startResize}
              onKeyDown={(event) => {
                const box = frame.current?.getBoundingClientRect().width ?? 0;
                if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
                  event.preventDefault();
                  const step = event.key === "ArrowLeft" ? -40 : 40;
                  updateAttributes({
                    width: Math.max(MIN_WIDTH, Math.round(box + step)),
                  });
                }
              }}
              className="wiki-image-handle"
            />
          )}
        </div>
      )}
      {editable ? (
        <input
          className="wiki-caption"
          value={node.attrs.alt ?? ""}
          placeholder={t("webWiki.bildunterschrift")}
          aria-label={t("webWiki.bildunterschrift")}
          onChange={(event) =>
            updateAttributes({ alt: event.target.value || null })
          }
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              editor.commands.focus();
            }
          }}
        />
      ) : (
        node.attrs.alt && (
          <figcaption className="wiki-caption">{node.attrs.alt}</figcaption>
        )
      )}
    </NodeViewWrapper>
  );
}

/** Image and callout with their editor views (the static render keeps the plain ones). */
export const viewExtensions = {
  image: WikiImage.extend({
    addNodeView: () => ReactNodeViewRenderer(ImageView),
  }),
  callout: Callout.extend({
    addNodeView: () => ReactNodeViewRenderer(CalloutView),
  }),
};
