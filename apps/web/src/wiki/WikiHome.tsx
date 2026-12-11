import { Link, useNavigate } from "@tanstack/react-router";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { useActors, useProjects } from "../shell/data";
import { PageColumn, PageHeader } from "../shell/PageHeader";
import { timeAgo } from "../tasks/model";
import { ActorName } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { EmptyState } from "../ui/EmptyState";
import { IconPin, IconPlus, IconSearch } from "../ui/icons";
import { useWikiActions } from "./actions";
import { SearchResults, useSections } from "./DocTree";
import { type MemoryView, MemoryViewPage } from "./MemoryViews";
import { type DocItem, parseTime } from "./model";

const sectionTitle = "pb-2.5 text-eyebrow font-semibold text-text-2";

function Edited({ doc }: { doc: DocItem }) {
  const language = useLanguage();
  const { byHandle } = useActors();
  const editor = doc.editor ? byHandle.get(doc.editor) : undefined;
  return (
    <span className="flex min-w-0 items-center gap-1 text-meta text-text-3">
      {editor && <ActorName actor={editor} className="truncate text-text-2" />}
      {editor && <span aria-hidden="true">·</span>}
      <span suppressHydrationWarning className="shrink-0">
        {timeAgo(
          new Date(parseTime(doc.updatedAt)).toISOString(),
          undefined,
          language,
        )}
      </span>
    </span>
  );
}

/**
 * `/wiki`: where to start. Angeheftet, Zuletzt bearbeitet (with who and
 * when) and the top pages of every project; never an empty screen.
 */
export function WikiHome({
  requested,
  treeButton,
  view,
}: {
  requested: boolean;
  treeButton?: ReactNode;
  /** One of the quiet views behind the tree instead of the start page. */
  view?: MemoryView;
}) {
  const t = useT();
  const navigate = useNavigate({ from: "/wiki/" });
  const actions = useWikiActions();
  const { docs, sections } = useSections();
  const { bySlug, hue } = useProjects();
  const [query, setQuery] = useState("");
  const started = useRef(false);

  // "Neue Seite im Wiki" from the command palette.
  useEffect(() => {
    if (!requested || started.current) return;
    started.current = true;
    void navigate({
      search: (previous) => ({ ...previous, neu: undefined }),
      replace: true,
    }).then(() => actions.create());
  }, [requested, navigate, actions]);

  const pinned = useMemo(
    () =>
      docs
        .filter((doc) => doc.pinnedAt)
        .sort((a, b) => (a.pinnedAt ?? "").localeCompare(b.pinnedAt ?? "")),
    [docs],
  );
  const recent = useMemo(
    () =>
      [...docs]
        .sort((a, b) => parseTime(b.updatedAt) - parseTime(a.updatedAt))
        .slice(0, 8),
    [docs],
  );
  const projectName = (slug: string | null) =>
    (slug && bySlug.get(slug)?.name) || t("webWiki.allgemein");

  return (
    <PageColumn>
      <PageHeader
        title={t("areas.wikiName")}
        meta={t("webWiki.pageCount", { count: docs.length })}
        actions={
          <>
            {/* An empty wiki offers "Erste Seite anlegen" instead. */}
            {docs.length > 0 && (
              <Button
                icon={<IconPlus />}
                shortcut="wiki.new"
                onClick={() => void actions.create()}
                className="max-sm:[&_kbd]:hidden"
              >
                {t("webWiki.neueSeite")}
              </Button>
            )}
            {treeButton}
          </>
        }
      />
      <label className="well group/search mb-8 flex h-11 items-center gap-2.5 rounded-full px-4 text-text-2 transition-shadow duration-150 focus-within:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_4px_rgb(111_157_255/0.2)] min-[1200px]:hidden">
        <IconSearch size={16} className="shrink-0" />
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") setQuery("");
          }}
          type="search"
          enterKeyHint="search"
          placeholder={t("webWiki.seitenSuchen")}
          aria-label={t("webWiki.seitenSuchen")}
          className="min-w-0 flex-1 bg-transparent text-base text-text outline-none placeholder:text-text-3"
        />
      </label>
      {view ? (
        <MemoryViewPage view={view} />
      ) : query.trim() ? (
        <div className="-mx-3 flex min-h-[40vh] flex-col">
          <SearchResults query={query.trim()} onNavigate={() => setQuery("")} />
        </div>
      ) : docs.length === 0 ? (
        <EmptyState
          action={
            <Button
              variant="primary"
              icon={<IconPlus />}
              onClick={() => void actions.create()}
            >
              {t("webWiki.ersteSeiteAnlegen")}
            </Button>
          }
        >
          {t("webWiki.hierSammeltIhrWas")}
        </EmptyState>
      ) : (
        <div className="flex flex-col gap-10">
          {pinned.length > 0 && (
            <section aria-labelledby="wiki-pinned">
              <h2 id="wiki-pinned" className={sectionTitle}>
                <span className="flex items-center gap-1.5">
                  <IconPin size={13} />
                  {t("webWiki.angeheftet")}
                </span>
              </h2>
              <ul className="grid gap-3 sm:grid-cols-2">
                {pinned.map((doc) => (
                  <li key={doc.id}>
                    <Link
                      to="/wiki/$slug"
                      params={{ slug: doc.slug }}
                      className="glass-tile press flex min-h-[76px] flex-col justify-between gap-2 rounded-[18px] px-[18px] py-3.5 outline-none transition-[filter] duration-150 hover-fine:brightness-125 focus-visible:outline-solid"
                    >
                      <span className="line-clamp-2 text-title font-semibold text-balance text-text">
                        {doc.title}
                      </span>
                      <span className="flex min-w-0 items-center gap-[7px] text-meta text-text-2">
                        <Bead
                          hue={doc.project ? hue(doc.project) : "#dfe6f5"}
                        />
                        <span className="truncate">
                          {projectName(doc.project)}
                        </span>
                      </span>
                    </Link>
                  </li>
                ))}
              </ul>
            </section>
          )}

          <section aria-labelledby="wiki-recent">
            <h2 id="wiki-recent" className={sectionTitle}>
              {t("webWiki.zuletztBearbeitet")}
            </h2>
            <ul className="flex flex-col">
              {recent.map((doc) => (
                <li key={doc.id}>
                  <Link
                    to="/wiki/$slug"
                    params={{ slug: doc.slug }}
                    className="-mx-3 flex min-h-12 items-center gap-3 rounded-[12px] px-3 py-2 outline-none transition-colors duration-150 hover-fine:bg-fill-1 focus-visible:outline-solid max-sm:flex-col max-sm:items-start max-sm:gap-0.5"
                  >
                    <span className="flex min-w-0 flex-1 items-center gap-2 max-sm:w-full">
                      <span className="truncate text-body font-medium text-text">
                        {doc.title}
                      </span>
                      {doc.kind === "playbook" && (
                        <Chip className="h-[22px] shrink-0 text-[11px]">
                          {t("webWiki.playbook")}
                        </Chip>
                      )}
                      {doc.stale && (
                        <Chip
                          tone="warn"
                          className="h-[22px] shrink-0 text-[11px]"
                        >
                          {t("webWiki.pruefen")}
                        </Chip>
                      )}
                    </span>
                    <span className="flex shrink-0 items-center gap-2 max-sm:w-full">
                      <span className="flex min-w-0 items-center gap-[7px] text-meta text-text-3">
                        <Bead
                          hue={doc.project ? hue(doc.project) : "#dfe6f5"}
                        />
                        <span className="max-w-[140px] truncate">
                          {projectName(doc.project)}
                        </span>
                      </span>
                      <Edited doc={doc} />
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>

          <section aria-labelledby="wiki-projects">
            <h2 id="wiki-projects" className={sectionTitle}>
              {t("webWiki.nachProjekt")}
            </h2>
            <div className="grid gap-x-6 gap-y-6 sm:grid-cols-2">
              {sections.map((section) => (
                <div key={section.project ?? "general"} className="min-w-0">
                  <p className="flex items-center gap-[7px] pb-1.5 text-meta font-semibold text-text">
                    <Bead
                      hue={section.project ? hue(section.project) : "#dfe6f5"}
                    />
                    <span className="truncate">{section.label}</span>
                    <span className="font-normal text-text-3">
                      {countPages(section.nodes)}
                    </span>
                  </p>
                  <ul className="flex flex-col">
                    {section.nodes.slice(0, 5).map((node) => (
                      <li key={node.id}>
                        <Link
                          to="/wiki/$slug"
                          params={{ slug: node.slug }}
                          className="-mx-2 flex h-9 items-center rounded-[10px] px-2 text-[14px] font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-1 hover-fine:text-text focus-visible:outline-solid pointer-coarse:h-11"
                        >
                          <span className="truncate">{node.title}</span>
                        </Link>
                      </li>
                    ))}
                  </ul>
                  {section.nodes.length > 5 && (
                    <p className="pt-1 text-meta text-text-3">
                      {t("webWiki.undWeitereImSeitenbaum", {
                        value: section.nodes.length - 5,
                      })}
                    </p>
                  )}
                </div>
              ))}
            </div>
          </section>
        </div>
      )}
    </PageColumn>
  );
}

function countPages(nodes: { children: unknown[] }[]): number {
  return nodes.reduce(
    (sum, node) =>
      sum + 1 + countPages(node.children as { children: unknown[] }[]),
    0,
  );
}
