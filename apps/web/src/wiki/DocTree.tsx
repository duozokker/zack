import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  type DragEvent,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useLanguage, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { opQuery } from "../lib/api";
import { useProjects } from "../shell/data";
import { cx } from "../ui/cx";
import {
  IconChevron,
  IconFolder,
  IconForward,
  IconLink,
  IconMore,
  IconPin,
  IconPlus,
  IconSearch,
  IconTrash,
  IconWiki,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { Menu } from "../ui/Menu";
import { Tooltip } from "../ui/Tooltip";
import { ArchiveLink, useArchived } from "./Archive";
import {
  copyText,
  docsQuery,
  pageUrl,
  type Target,
  useWikiActions,
} from "./actions";
import { MemoryViewLinks } from "./MemoryViews";
import { MovePicker } from "./MovePicker";
import {
  ancestors,
  buildSections,
  matchesTitle,
  type Section,
  type TreeNode,
  visibleRows,
} from "./model";

const COLLAPSED_KEY = "zack.wiki.collapsed";
const DRAG_TYPE = "application/x-zack-doc";

type Drop = { id: string; zone: "before" | "inside" | "after" } | null;

function useCollapsed() {
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  useEffect(() => {
    try {
      const stored = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]");
      if (Array.isArray(stored)) setCollapsed(new Set(stored.map(String)));
    } catch {
      // Unreadable storage: everything starts expanded.
    }
  }, []);
  const update = (next: ReadonlySet<string>) => {
    setCollapsed(next);
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]));
    } catch {
      // Private mode: the tree still works, it just forgets.
    }
  };
  return [collapsed, update] as const;
}

/** The pages as sections and trees, from the cached list. */
export function useSections() {
  const language = useLanguage();
  const { data: docs = [] } = useQuery(docsQuery);
  const { list: projects } = useProjects();
  const sections = useMemo(
    () => buildSections(docs, projects, language),
    [docs, projects, language],
  );
  return { docs, sections };
}

const rowBase =
  "group/row relative flex h-[34px] items-center rounded-[10px] text-[14px] font-medium outline-none transition-colors duration-150 pointer-coarse:h-11 pointer-coarse:text-body";
const rowAction =
  "press flex size-6 items-center justify-center rounded-control text-text-3 outline-none hover-fine:bg-contrast/[0.08] hover-fine:text-text focus-visible:outline-solid pointer-coarse:size-9";

/**
 * The page tree (Seitenbaum): search, "Neue Seite", Angeheftet, then one
 * section per project. Clicking a title opens the page and unfolds its
 * children; the chevron only folds. Drag a row before, into or after
 * another, or use ⌘⇧ + arrows; every move can be undone.
 */
export function DocTree({
  current,
  searchRef,
  onNavigate,
  footer,
}: {
  current?: string;
  searchRef?: RefObject<HTMLInputElement | null>;
  /** Called after a page link was followed (closes the drawer). */
  onNavigate?: () => void;
  /** Extra controls at the right of the tree's footer. */
  footer?: ReactNode;
}) {
  const t = useT();
  const { docs, sections } = useSections();
  const actions = useWikiActions();
  const [collapsed, setCollapsed] = useCollapsed();
  const [focused, setFocused] = useState<string | undefined>(current);
  const [dragging, setDragging] = useState<TreeNode | null>(null);
  const [drop, setDrop] = useState<Drop>(null);
  const [sectionDrop, setSectionDrop] = useState<string | null | undefined>();
  const [query, setQuery] = useState("");
  const [moving, setMoving] = useState<TreeNode | null>(null);
  /** The row whose "⋯" menu is open (also from a right click). */
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const archived = useArchived();
  const treeRef = useRef<HTMLDivElement>(null);
  const ownSearch = useRef<HTMLInputElement>(null);
  const searchField = searchRef ?? ownSearch;

  const rows = useMemo(
    () => visibleRows(sections, collapsed),
    [sections, collapsed],
  );
  const bySlug = useMemo(
    () => new Map(rows.map((row) => [row.node.slug, row])),
    [rows],
  );
  const pinned = useMemo(
    () =>
      docs
        .filter((doc) => doc.pinnedAt)
        .sort((a, b) => (a.pinnedAt ?? "").localeCompare(b.pinnedAt ?? "")),
    [docs],
  );

  // Opening a page shows where it is: its parents and its own children
  // unfold. Once per opened page; folding any of them afterwards is the
  // reader's call, like in Notion, even while a subpage is open.
  const unfolded = useRef<string | undefined>(undefined);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs per opened page
  useEffect(() => {
    if (!current) return;
    setFocused(current);
    const doc = docs.find((d) => d.slug === current);
    if (!doc || unfolded.current === current) return;
    unfolded.current = current;
    const ids = [...ancestors(docs, doc).map((d) => d.id), doc.id];
    if (ids.some((id) => collapsed.has(id)))
      setCollapsed(new Set([...collapsed].filter((id) => !ids.includes(id))));
  }, [current, docs.length]);

  const focusRow = (slug: string | undefined) => {
    if (!slug) return;
    setFocused(slug);
    requestAnimationFrame(() =>
      treeRef.current
        ?.querySelector<HTMLElement>(`[data-slug="${CSS.escape(slug)}"]`)
        ?.focus(),
    );
  };
  const toggle = (node: TreeNode, expand?: boolean) => {
    const isCollapsed = collapsed.has(node.id);
    if ((expand ?? isCollapsed) === !isCollapsed) return;
    const next = new Set(collapsed);
    if (isCollapsed) next.delete(node.id);
    else next.add(node.id);
    setCollapsed(next);
  };

  const currentDoc = docs.find((d) => d.slug === current);
  const newPage = (parent?: TreeNode | null, project?: string | null) =>
    void actions.create({
      parent: parent ?? null,
      project: parent ? undefined : (project ?? currentDoc?.project ?? null),
    });

  useShortcut("wiki.move", (event) => {
    const row = bySlug.get(focused ?? current ?? "");
    if (!row) return;
    const { node, parent } = row;
    const siblings =
      parent?.children ??
      sections.find((s) => s.project === node.project)?.nodes ??
      [];
    const index = siblings.findIndex((n) => n.id === node.id);
    let target: Target | undefined;
    if (event.key === "ArrowUp" && index > 0)
      target = { kind: "before", sibling: siblings[index - 1] };
    if (event.key === "ArrowDown" && index < siblings.length - 1)
      target = { kind: "after", sibling: siblings[index + 1] };
    if (event.key === "ArrowRight" && index > 0)
      target = { kind: "inside", parent: siblings[index - 1] };
    if (event.key === "ArrowLeft" && parent)
      target = { kind: "after", sibling: parent };
    if (!target) return;
    if (target.kind === "inside") toggle(target.parent, true);
    void actions.move(node, target).then(() => focusRow(node.slug));
  });

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const index = rows.findIndex((r) => r.node.slug === focused);
    const row = rows[index];
    const handled = () => {
      event.preventDefault();
      event.stopPropagation();
    };
    if (event.key === "ArrowDown") {
      handled();
      focusRow(rows[Math.min(rows.length - 1, index + 1)]?.node.slug);
    } else if (event.key === "ArrowUp") {
      handled();
      if (index <= 0) searchField.current?.focus();
      else focusRow(rows[index - 1]?.node.slug);
    } else if (event.key === "Home") {
      handled();
      focusRow(rows[0]?.node.slug);
    } else if (event.key === "End") {
      handled();
      focusRow(rows.at(-1)?.node.slug);
    } else if (event.key === "ArrowRight" && row) {
      handled();
      if (row.node.children.length && collapsed.has(row.node.id))
        toggle(row.node, true);
      else if (row.node.children.length) focusRow(row.node.children[0].slug);
    } else if (event.key === "ArrowLeft" && row) {
      handled();
      if (row.node.children.length && !collapsed.has(row.node.id))
        toggle(row.node, false);
      else if (row.parent) focusRow(row.parent.slug);
    }
  };

  const canDropOn = (node: TreeNode) => {
    if (!dragging) return false;
    const blocked = new Set<string>();
    const walk = (n: TreeNode) => {
      blocked.add(n.id);
      n.children.forEach(walk);
    };
    walk(dragging);
    return !blocked.has(node.id);
  };
  const onRowDragOver = (event: DragEvent, node: TreeNode) => {
    if (!dragging || !event.dataTransfer.types.includes(DRAG_TYPE)) return;
    if (!canDropOn(node)) {
      setDrop(null);
      return;
    }
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    const rect = event.currentTarget.getBoundingClientRect();
    const y = (event.clientY - rect.top) / rect.height;
    const zone = y < 0.28 ? "before" : y > 0.72 ? "after" : "inside";
    if (drop?.id !== node.id || drop.zone !== zone)
      setDrop({ id: node.id, zone });
  };
  const endDrag = () => {
    setDragging(null);
    setDrop(null);
    setSectionDrop(undefined);
  };

  const rowMenu = (node: TreeNode) => (
    <Menu
      label={t("webWiki.aktionenFuer", { title: node.title })}
      open={menuFor === node.id}
      onOpenChange={(open) => setMenuFor(open ? node.id : null)}
      trigger={
        <button type="button" tabIndex={-1} className={rowAction}>
          <IconMore size={14} />
        </button>
      }
      items={[
        {
          label: t("webWiki.neueUnterseite"),
          icon: <IconPlus size={14} />,
          onSelect: () => newPage(node),
        },
        {
          label: node.pinnedAt ? t("webWiki.loesen") : t("webWiki.anheften"),
          icon: <IconPin size={14} />,
          onSelect: () => void actions.setPinned(node, !node.pinnedAt),
        },
        {
          label: t("webWiki.linkKopieren"),
          icon: <IconLink size={14} />,
          onSelect: () =>
            void copyText(pageUrl(node.slug), t("webWiki.linkCopied"), t),
        },
        {
          label: t("webWiki.verschieben"),
          icon: <IconForward size={14} />,
          onSelect: () => setMoving(node),
        },
        "separator",
        {
          label: t("webWiki.archivieren"),
          icon: <IconTrash size={14} />,
          tone: "danger",
          onSelect: () => void actions.archive(node, current),
        },
      ]}
    />
  );

  const renderRow = (
    row: (typeof rows)[number],
    position: number,
    size: number,
  ) => {
    const { node, depth } = row;
    const active = node.slug === current;
    const expanded = node.children.length ? !collapsed.has(node.id) : undefined;
    const indicator = drop?.id === node.id ? drop.zone : null;
    return (
      // biome-ignore lint/a11y/noStaticElementInteractions: drag source and drop target; the link inside is the focusable tree item
      <div
        key={node.id}
        className={cx(
          rowBase,
          active
            ? "glass-lit text-text"
            : "text-text-2 hover-fine:bg-fill-1 hover-fine:text-text",
          indicator === "inside" &&
            "bg-strom/15 shadow-[inset_0_0_0_1.5px_rgb(111_157_255/0.6)]",
          dragging?.id === node.id && "opacity-40",
        )}
        onContextMenu={(event) => {
          event.preventDefault();
          setMenuFor(node.id);
        }}
        draggable
        onDragStart={(event) => {
          event.dataTransfer.setData(DRAG_TYPE, node.slug);
          event.dataTransfer.effectAllowed = "move";
          setDragging(node);
        }}
        onDragEnd={endDrag}
        onDragOver={(event) => onRowDragOver(event, node)}
        onDrop={(event) => {
          event.preventDefault();
          if (dragging && drop && drop.id === node.id && canDropOn(node)) {
            const target: Target =
              drop.zone === "inside"
                ? { kind: "inside", parent: node }
                : { kind: drop.zone, sibling: node };
            if (target.kind === "inside") toggle(node, true);
            void actions.move(dragging, target, true);
          }
          endDrag();
        }}
      >
        {indicator && indicator !== "inside" && (
          <span
            aria-hidden="true"
            className={cx(
              "pointer-events-none absolute right-1 h-0.5 rounded-full bg-strom",
              indicator === "before" ? "-top-px" : "-bottom-px",
            )}
            style={{ left: 10 + depth * 14 }}
          />
        )}
        {node.children.length > 0 && (
          <button
            type="button"
            tabIndex={-1}
            aria-label={
              expanded ? t("webWiki.zuklappen") : t("webWiki.aufklappen")
            }
            onClick={() => toggle(node)}
            className="absolute z-[1] flex size-5 items-center justify-center rounded-[5px] text-text-3 outline-none hover-fine:bg-contrast/[0.08] hover-fine:text-text pointer-coarse:size-8"
            style={{ left: 4 + depth * 14 }}
          >
            <IconChevron
              size={12}
              className={cx(
                "transition-transform duration-150 ease-[var(--ease-out)] motion-reduce:transition-none",
                expanded && "rotate-90",
              )}
            />
          </button>
        )}
        <Link
          to="/wiki/$slug"
          params={{ slug: node.slug }}
          role="treeitem"
          aria-level={depth + 1}
          aria-expanded={expanded}
          aria-selected={active}
          aria-posinset={position}
          aria-setsize={size}
          data-slug={node.slug}
          tabIndex={node.slug === (focused ?? rows[0]?.node.slug) ? 0 : -1}
          onFocus={() => setFocused(node.slug)}
          onClick={() => {
            if (node.children.length) toggle(node, true);
            onNavigate?.();
          }}
          draggable={false}
          title={node.title.length > 28 ? node.title : undefined}
          className={cx(
            "flex h-full min-w-0 flex-1 items-center rounded-control pr-2 outline-none group-hover/row:pr-14 group-focus-within/row:pr-14 focus-visible:outline-solid",
            active && "pointer-coarse:pr-20",
          )}
          style={{ paddingLeft: 26 + depth * 14 }}
        >
          <span className={cx("truncate", active && "font-semibold")}>
            {node.title}
          </span>
        </Link>
        <div
          className={cx(
            "absolute right-1 flex items-center opacity-0 transition-opacity duration-150 group-hover/row:opacity-100 group-focus-within/row:opacity-100 has-[[data-popup-open]]:opacity-100 motion-reduce:transition-none",
            // Touch has no hover: only the open page shows its actions.
            active && "pointer-coarse:opacity-100",
          )}
        >
          <Tooltip content={t("webWiki.neueUnterseite")}>
            <button
              type="button"
              tabIndex={-1}
              aria-label={t("webWiki.newSubpageInPage", {
                title: node.title,
              })}
              onClick={() => newPage(node)}
              className={rowAction}
            >
              <IconPlus size={14} />
            </button>
          </Tooltip>
          {rowMenu(node)}
        </div>
      </div>
    );
  };

  const renderSection = (section: Section) => {
    const inSection = new Set<string>();
    const walk = (nodes: TreeNode[]) => {
      for (const node of nodes) {
        inSection.add(node.id);
        walk(node.children);
      }
    };
    walk(section.nodes);
    const sectionRows = rows.filter((row) => inSection.has(row.node.id));
    const key = section.project ?? "__general";
    return (
      <div key={key} className="flex flex-col gap-px">
        {/* biome-ignore lint/a11y/noStaticElementInteractions: drop zone for dragging a page to the top level of a section */}
        <div
          className={cx(
            "group/section flex h-8 items-center justify-between rounded-[10px] pr-1 pl-2.5",
            sectionDrop === section.project && "bg-strom/15",
          )}
          onDragOver={(event) => {
            if (!dragging) return;
            event.preventDefault();
            setSectionDrop(section.project);
            setDrop(null);
          }}
          onDragLeave={() => setSectionDrop(undefined)}
          onDrop={(event) => {
            event.preventDefault();
            if (dragging) {
              void actions.move(
                dragging,
                { kind: "section", project: section.project },
                true,
              );
            }
            endDrag();
          }}
        >
          <span className="flex min-w-0 items-center gap-1.5 truncate text-eyebrow font-semibold text-text-3">
            {section.project && <IconFolder size={12} className="shrink-0" />}
            <span className="truncate">{section.label}</span>
          </span>
          <Tooltip
            content={t("webWiki.newPageInSection", { label: section.label })}
          >
            <button
              type="button"
              tabIndex={-1}
              aria-label={t("webWiki.newPageInSection", {
                label: section.label,
              })}
              onClick={() => newPage(null, section.project)}
              className={cx(
                rowAction,
                "opacity-0 transition-opacity duration-150 group-hover/section:opacity-100 focus-visible:opacity-100",
              )}
            >
              <IconPlus size={14} />
            </button>
          </Tooltip>
        </div>
        {sectionRows.map((row, index) =>
          renderRow(row, index + 1, sectionRows.length),
        )}
      </div>
    );
  };

  const trimmed = query.trim();
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex items-center gap-1.5 px-3 pb-3">
        <label className="well group/search flex h-9 min-w-0 flex-1 items-center gap-2 rounded-full px-3 text-text-2 transition-shadow duration-150 focus-within:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_4px_rgb(111_157_255/0.2)] pointer-coarse:h-11">
          <IconSearch size={14} className="shrink-0" />
          <input
            ref={searchField}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                if (query) setQuery("");
                else event.currentTarget.blur();
                event.stopPropagation();
              }
              if (event.key === "ArrowDown" || event.key === "Enter") {
                const first = event.currentTarget
                  .closest("[data-doc-tree]")
                  ?.querySelector<HTMLElement>(
                    query ? "[data-result]" : '[role="treeitem"]',
                  );
                if (first) {
                  event.preventDefault();
                  if (event.key === "Enter" && query) first.click();
                  else first.focus();
                }
              }
            }}
            type="search"
            enterKeyHint="search"
            placeholder={t("webWiki.seitenSuchen")}
            aria-label={t("webWiki.seitenSuchen")}
            className="min-w-0 flex-1 bg-transparent text-meta text-text outline-none placeholder:text-text-3 pointer-coarse:text-base"
          />
          <Kbd shortcut="search" className="group-focus-within/search:hidden" />
        </label>
        {/* The start page has its own "Neue Seite": one way there, not two. */}
        {current !== undefined && (
          <Tooltip content={t("webWiki.neueSeite")} shortcut="wiki.new">
            <button
              type="button"
              aria-label={t("webWiki.neueSeite")}
              onClick={() => newPage()}
              className="press flex size-9 shrink-0 items-center justify-center rounded-full text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid pointer-coarse:size-11"
            >
              <IconPlus />
            </button>
          </Tooltip>
        )}
      </div>

      <div data-doc-tree className="flex min-h-0 flex-1 flex-col">
        {trimmed ? (
          <SearchResults
            query={trimmed}
            current={current}
            onNavigate={() => {
              setQuery("");
              onNavigate?.();
            }}
          />
        ) : (
          <div
            ref={treeRef}
            role="tree"
            aria-label={t("webWiki.seitenbaum")}
            tabIndex={-1}
            onKeyDown={onKeyDown}
            className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto overscroll-contain px-3 pb-6"
          >
            {pinned.length > 0 && (
              <section
                className="flex flex-col gap-px"
                aria-label={t("webWiki.angeheftet")}
              >
                <div className="flex h-8 items-center gap-1.5 pl-2.5 text-eyebrow font-semibold text-text-3">
                  <IconPin size={12} />
                  {t("webWiki.angeheftet")}
                </div>
                {pinned.map((doc) => (
                  <Link
                    key={doc.id}
                    to="/wiki/$slug"
                    params={{ slug: doc.slug }}
                    onClick={onNavigate}
                    className={cx(
                      rowBase,
                      "pr-2 pl-[26px] focus-visible:outline-solid",
                      doc.slug === current
                        ? "text-text"
                        : "text-text-2 hover-fine:bg-fill-1 hover-fine:text-text",
                    )}
                  >
                    <span className="truncate">{doc.title}</span>
                  </Link>
                ))}
              </section>
            )}
            {sections.map(renderSection)}
            {sections.length === 0 && (
              <div className="flex flex-col items-start gap-2 px-2.5 pt-2 text-meta text-text-3">
                {t("webWiki.nochKeineSeiten")}
                <button
                  type="button"
                  onClick={() => newPage()}
                  className="press rounded-full bg-fill-2 px-3 py-1.5 font-medium text-text outline-none hover-fine:bg-fill-3 focus-visible:outline-solid"
                >
                  {t("webWiki.ersteSeiteAnlegen")}
                </button>
              </div>
            )}
          </div>
        )}
      </div>
      {/* Quiet links at the end of the tree (Archiv, Ruhend & Verblasst,
          Import-Prüfung), never tabs. The docked tree adds its hide button here. */}
      <div className="flex min-h-12 flex-wrap items-center gap-1 border-t border-line px-3 py-2">
        {archived.length > 0 && <ArchiveLink count={archived.length} />}
        <MemoryViewLinks />
        <span className="flex-1" />
        {footer}
      </div>
      <MovePicker
        node={moving}
        onClose={() => setMoving(null)}
        onMove={(target) => {
          if (moving) void actions.move(moving, target);
          setMoving(null);
        }}
      />
    </div>
  );
}

/**
 * Search: titles match instantly from the list, then "Im Text" hits from
 * the server with the sentence they matched in.
 */
export function SearchResults({
  query,
  current,
  onNavigate,
}: {
  query: string;
  current?: string;
  onNavigate?: () => void;
}) {
  const t = useT();
  const { docs } = useSections();
  const deferred = useDeferredValue(query);
  const titles = useMemo(
    () => docs.filter((doc) => matchesTitle(doc.title, query)).slice(0, 12),
    [docs, query],
  );
  const { data } = useQuery({
    ...opQuery("search", { query: deferred, limit: 20 }),
    placeholderData: (previous) => previous,
  });
  const inText = (data?.docs ?? []).filter(
    (hit) => hit.snippet && !titles.some((doc) => doc.slug === hit.slug),
  );
  const navigate = useNavigate();
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const items = [
      ...event.currentTarget.querySelectorAll<HTMLElement>("[data-result]"),
    ];
    const index = items.indexOf(document.activeElement as HTMLElement);
    event.preventDefault();
    if (event.key === "ArrowUp" && index <= 0)
      (
        event.currentTarget
          .closest("[data-doc-tree]")
          ?.parentElement?.querySelector("input") as HTMLElement | null
      )?.focus();
    else items[event.key === "ArrowDown" ? index + 1 : index - 1]?.focus();
  };
  const result = (slug: string, title: string, snippet?: string | null) => (
    <Link
      key={slug}
      data-result
      to="/wiki/$slug"
      params={{ slug }}
      onClick={onNavigate}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          onNavigate?.();
          void navigate({ to: "/wiki/$slug", params: { slug } });
        }
      }}
      className={cx(
        "flex flex-col gap-0.5 rounded-[10px] px-2.5 py-2 text-[14px] font-medium outline-none transition-colors duration-150 focus-visible:outline-solid",
        slug === current
          ? "glass-lit text-text"
          : "text-text-2 hover-fine:bg-fill-1 hover-fine:text-text focus-visible:bg-fill-1",
      )}
    >
      <span className="flex min-w-0 items-center gap-2">
        <IconWiki size={14} className="shrink-0 text-text-3" />
        <span className="truncate">{title}</span>
      </span>
      {snippet && (
        <span className="line-clamp-2 pl-[22px] text-meta font-normal text-text-3">
          {snippet}
        </span>
      )}
    </Link>
  );
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: arrow keys move between the result links inside
    <div
      onKeyDown={onKeyDown}
      className="flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-3 pb-6"
    >
      {titles.length > 0 && (
        <p className="px-2.5 pb-1 text-eyebrow font-semibold text-text-3">
          {t("errors.fieldTitle")}
        </p>
      )}
      {titles.map((doc) => result(doc.slug, doc.title))}
      {inText.length > 0 && (
        <p className="px-2.5 pt-3 pb-1 text-eyebrow font-semibold text-text-3">
          {t("webWiki.imText")}
        </p>
      )}
      {inText.map((hit) => result(hit.slug, hit.title, hit.snippet))}
      {titles.length === 0 && inText.length === 0 && data && (
        <p className="px-2.5 pt-1 text-meta text-text-3">
          {t("webWiki.nichtsGefundenFuerVersuch", { query })}
        </p>
      )}
    </div>
  );
}
