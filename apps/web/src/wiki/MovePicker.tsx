import { useMemo, useRef, useState } from "react";
import { useT } from "../i18n";
import { useProjects } from "../shell/data";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { IconFolder, IconWiki } from "../ui/icons";
import type { Target } from "./actions";
import { useSections } from "./DocTree";
import { matchesTitle, subtree, type TreeNode } from "./model";

type Choice = {
  key: string;
  label: string;
  detail?: string;
  depth: number;
  target: Target;
  kind: "project" | "page";
};

/**
 * "Verschieben …": choose a project (the page goes to its top level) or a
 * page (the page goes below it), for people who do not drag.
 */
export function MovePicker({
  node,
  onClose,
  onMove,
}: {
  node: TreeNode | null;
  onClose: () => void;
  onMove: (target: Target) => void;
}) {
  const t = useT();
  const { sections } = useSections();
  const { list: projects } = useProjects();
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLInputElement>(null);

  const choices = useMemo(() => {
    if (!node) return [];
    const blocked = new Set(subtree(node).map((n) => n.id));
    const list: Choice[] = [];
    const named = new Map(projects.map((p) => [p.slug, p.name]));
    const sectionFor = (project: string | null) =>
      sections.find((s) => s.project === project);
    const roots: (string | null)[] = [null, ...projects.map((p) => p.slug)];
    for (const project of roots) {
      const label = project
        ? (named.get(project) ?? project)
        : t("webWiki.allgemein");
      list.push({
        key: `project:${project}`,
        label,
        detail: t("webWiki.topLevel"),
        depth: 0,
        kind: "project",
        target: { kind: "section", project },
      });
      const walk = (nodes: TreeNode[], depth: number) => {
        for (const page of nodes) {
          if (blocked.has(page.id)) continue;
          list.push({
            key: page.id,
            label: page.title,
            depth,
            kind: "page",
            target: { kind: "inside", parent: page },
          });
          walk(page.children, depth + 1);
        }
      };
      walk(sectionFor(project)?.nodes ?? [], 1);
    }
    const q = query.trim();
    return q
      ? list
          .filter((choice) => matchesTitle(choice.label, q))
          .map((c) => ({ ...c, depth: 0 }))
      : list;
  }, [node, sections, projects, query, t]);

  const choose = (choice: Choice | undefined) => {
    if (choice) onMove(choice.target);
  };

  return (
    <Dialog
      open={node !== null}
      onOpenChange={(open) => {
        if (!open) {
          setQuery("");
          setSelected(0);
          onClose();
        }
      }}
      title={
        node
          ? t("webWiki.verschieben2", { title: node.title })
          : t("webWiki.verschieben3")
      }
      description={t("webWiki.waehleEinProjektOder")}
      initialFocus={input}
      placement="top"
    >
      <div className="flex flex-col gap-2">
        <input
          ref={input}
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setSelected(0);
          }}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setSelected((i) => Math.min(choices.length - 1, i + 1));
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setSelected((i) => Math.max(0, i - 1));
            } else if (event.key === "Enter") {
              event.preventDefault();
              choose(choices[selected]);
            }
          }}
          placeholder={t("webWiki.zielSuchen")}
          aria-label={t("webWiki.zielSuchen")}
          aria-controls="wiki-move-targets"
          aria-activedescendant={
            choices[selected] ? `move-${choices[selected].key}` : undefined
          }
          className="well h-10 rounded-full px-4 text-meta text-text outline-none placeholder:text-text-3 focus-visible:shadow-[inset_0_0_0_1.5px_var(--color-strom)] pointer-coarse:h-11 pointer-coarse:text-base"
        />
        <div
          id="wiki-move-targets"
          role="listbox"
          aria-label={t("webWiki.ziele")}
          className="flex max-h-[50vh] flex-col gap-px overflow-y-auto"
        >
          {choices.map((choice, index) => (
            <button
              key={choice.key}
              id={`move-${choice.key}`}
              type="button"
              role="option"
              aria-selected={index === selected}
              tabIndex={-1}
              onMouseEnter={() => setSelected(index)}
              onClick={() => choose(choice)}
              className={cx(
                "flex h-9 shrink-0 items-center gap-2 rounded-[10px] pr-2 text-left text-[14px] font-medium outline-none pointer-coarse:h-11",
                index === selected ? "bg-fill-3 text-text" : "text-text-2",
              )}
              style={{ paddingLeft: 10 + choice.depth * 14 }}
            >
              {choice.kind === "project" ? (
                <IconFolder size={14} className="shrink-0 text-text-3" />
              ) : (
                <IconWiki size={14} className="shrink-0 text-text-3" />
              )}
              <span className="truncate">{choice.label}</span>
              {choice.detail && (
                <span className="shrink-0 text-meta font-normal text-text-3">
                  {choice.detail}
                </span>
              )}
            </button>
          ))}
          {choices.length === 0 && (
            <p className="px-2.5 py-2 text-meta text-text-3">
              {t("webWiki.keinZielGefunden")}
            </p>
          )}
        </div>
      </div>
    </Dialog>
  );
}
