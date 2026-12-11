import {
  NodeViewContent,
  type NodeViewProps,
  NodeViewWrapper,
  useEditorState,
} from "@tiptap/react";
import { useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../../i18n";
import { useLook } from "../../settings/look";
import { cx } from "../../ui/cx";
import { ArtifactFrame } from "./artifact";
import { blockKind } from "./extensions";
import { type MermaidResult, renderMermaid } from "./mermaid";

/** Languages offered in the picker; any other fence language is kept. */
const languages = [
  "bash",
  "css",
  "diff",
  "go",
  "html",
  "java",
  "js",
  "json",
  "jsx",
  "md",
  "php",
  "py",
  "rust",
  "sql",
  "swift",
  "ts",
  "tsx",
  "yaml",
];

/** Text that stops changing for `delay` ms. */
function useSettled(value: string, delay: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

/** True once the element has been near the viewport. */
function useSeen<T extends Element>() {
  const ref = useRef<T>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (!element || seen) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) setSeen(true);
      },
      { rootMargin: "400px 0px" },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [seen]);
  return [ref, seen] as const;
}

function Mermaid({ source, onEdit }: { source: string; onEdit: () => void }) {
  const t = useT();
  const [ref, seen] = useSeen<HTMLButtonElement>();
  const settled = useSettled(source, 250);
  const [result, setResult] = useState<MermaidResult | null>(null);
  // Drawn in the look's colours, and again when the look changes.
  const look = useLook();
  useEffect(() => {
    if (!seen) return;
    let live = true;
    void renderMermaid(settled, look).then((next) => {
      if (live) setResult(next);
    });
    return () => {
      live = false;
    };
  }, [seen, settled, look]);
  const failed = result && "error" in result;
  return (
    <button
      ref={ref}
      type="button"
      contentEditable={false}
      onClick={onEdit}
      aria-label={t("webWiki.diagrammBearbeiten")}
      className="wiki-diagram flex min-h-24 w-full items-center overflow-x-auto px-2 sm:px-4 py-5 outline-none"
    >
      {result && "svg" in result ? (
        // Mermaid renders with securityLevel "strict" (labels sanitized, no click handlers).
        <span
          className="mx-auto block"
          style={{ width: result.width, minWidth: result.width * 0.85 }}
          // biome-ignore lint/security/noDangerouslySetInnerHtml: sanitized Mermaid output
          dangerouslySetInnerHTML={{ __html: result.svg }}
        />
      ) : failed ? (
        <span className="w-full text-left font-mono text-[12px] leading-5 whitespace-pre-wrap text-danger">
          {result.error || t("webWiki.diagrammFehlerhaft")}
        </span>
      ) : (
        <span className="text-meta text-text-2">
          {t("webWiki.diagrammWirdGezeichnet")}
        </span>
      )}
    </button>
  );
}

/**
 * Code blocks. ```mermaid renders as a diagram and ```html artifact as a
 * sandboxed frame; the source shows while the cursor is inside it, after a
 * click on the preview, or with the "Quelltext" toggle.
 */
export function CodeBlockView({ node, editor, getPos }: NodeViewProps) {
  const _language = useLanguage();
  const t = useT();
  const kind = blockKind(node.attrs.language);
  const [showSource, setShowSource] = useState(false);
  const [copied, setCopied] = useState(false);
  const inside = useEditorState({
    editor,
    selector: ({ editor: current }) => {
      if (kind === "code" || !current) return false;
      const pos = getPos();
      if (typeof pos !== "number") return false;
      const { from, to } = current.state.selection;
      return (
        from > pos && to < pos + (current.state.doc.nodeAt(pos)?.nodeSize ?? 0)
      );
    },
  });
  const source = node.textContent;
  const settled = useSettled(source, 400);

  if (kind === "code")
    return (
      <NodeViewWrapper className="wiki-code-block group/code relative">
        <div
          contentEditable={false}
          className="absolute top-1.5 right-1.5 z-[1] flex items-center gap-1 opacity-0 transition-opacity duration-150 select-none group-hover/code:opacity-100 group-focus-within/code:opacity-100 pointer-coarse:opacity-100"
        >
          <select
            aria-label={t("settings.language")}
            value={node.attrs.language ?? ""}
            disabled={!editor.isEditable}
            onChange={(event) => {
              const pos = getPos();
              if (typeof pos !== "number") return;
              editor
                .chain()
                .command(({ tr }) => {
                  tr.setNodeMarkup(pos, undefined, {
                    ...node.attrs,
                    language: event.target.value || null,
                  });
                  return true;
                })
                .run();
            }}
            className="select-capsule h-7 text-[12px]"
          >
            <option value="">{t("webWiki.ohneSprache")}</option>
            {languages.map((language) => (
              <option key={language} value={language}>
                {language}
              </option>
            ))}
            {node.attrs.language &&
              !languages.includes(node.attrs.language) && (
                <option value={node.attrs.language}>
                  {node.attrs.language}
                </option>
              )}
          </select>
          <button
            type="button"
            onClick={() => {
              void navigator.clipboard.writeText(node.textContent).then(
                () => {
                  setCopied(true);
                  setTimeout(() => setCopied(false), 1400);
                },
                () => {},
              );
            }}
            className="press h-7 rounded-full bg-fill-2 px-2.5 text-[12px] font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-3 hover-fine:text-text focus-visible:outline-solid"
          >
            {copied ? t("webWiki.kopiert") : t("webWiki.kopieren")}
          </button>
        </div>
        <pre className="wiki-code">
          <NodeViewContent<"code"> as="code" />
        </pre>
      </NodeViewWrapper>
    );

  const editing = inside || showSource;
  const edit = () => {
    const pos = getPos();
    if (typeof pos === "number")
      editor
        .chain()
        .focus()
        .setTextSelection(pos + node.nodeSize - 1)
        .run();
  };

  return (
    <NodeViewWrapper
      className={cx("wiki-block", editing && "is-editing")}
      data-kind={kind}
    >
      <div
        contentEditable={false}
        className="flex h-10 items-center justify-between border-b border-line pr-2 pl-4 select-none"
      >
        <span className="text-eyebrow font-semibold text-text-2">
          {kind === "mermaid" ? t("webWiki.diagramm") : t("webWiki.artefakt")}
        </span>
        <button
          type="button"
          aria-pressed={editing}
          onClick={() => {
            if (inside) {
              setShowSource(false);
              editor.commands.blur();
            } else setShowSource(!showSource);
          }}
          className="press h-7 rounded-full px-3 text-[12.5px] font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid aria-pressed:bg-fill-3 aria-pressed:text-text"
        >
          {t("webWiki.quelltext")}
        </button>
      </div>
      {kind === "mermaid" ? (
        <Mermaid source={source} onEdit={edit} />
      ) : (
        <div contentEditable={false}>
          <ArtifactFrame source={settled} title={t("webWiki.htmlArtefakt")} />
        </div>
      )}
      <pre className={cx("wiki-code wiki-block-source", !editing && "hidden")}>
        <NodeViewContent<"code"> as="code" />
      </pre>
    </NodeViewWrapper>
  );
}
