import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useProjects } from "../shell/data";
import { timeAgo } from "../tasks/model";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { IconArchive } from "../ui/icons";
import { useWikiActions } from "./actions";
import { type DocItem, parseTime } from "./model";

export const archiveQuery = opQuery("doc.list", { limit: 500, archived: true });

/**
 * Archived pages, each with the subpages archived together with it, newest
 * first; "Wiederherstellen" brings them back (`doc.restore`), "Löschen"
 * (asked twice) removes them for good (`doc.delete`).
 */
export function useArchived() {
  const { data = [] } = useQuery(archiveQuery);
  return useMemo(() => {
    const archived = data.filter((doc) => doc.archivedAt);
    const byId = new Map(archived.map((doc) => [doc.id, doc]));
    // A subpage archived with its parent comes back with it: list only the top.
    const tops = archived.filter((doc) => {
      const parent = doc.parentId ? byId.get(doc.parentId) : undefined;
      return !parent || parent.archivedAt !== doc.archivedAt;
    });
    const below = (top: DocItem) => {
      let count = 0;
      const walk = (id: string) => {
        for (const doc of archived)
          if (doc.parentId === id && doc.archivedAt === top.archivedAt) {
            count++;
            walk(doc.id);
          }
      };
      walk(top.id);
      return count;
    };
    return tops
      .map((doc) => ({ doc, children: below(doc) }))
      .sort(
        (a, b) =>
          parseTime(b.doc.archivedAt ?? "") - parseTime(a.doc.archivedAt ?? ""),
      );
  }, [data]);
}

/** "Archiv (n)" at the end of the page tree, opening the list. */
export function ArchiveLink({ count }: { count: number }) {
  const language = useLanguage();
  const t = useT();
  const entries = useArchived();
  const [open, setOpen] = useState(false);
  const { bySlug } = useProjects();
  const actions = useWikiActions();
  const [busy, setBusy] = useState<string | null>(null);
  // Deleting asks once more: the first click arms the row's button.
  const [armed, setArmed] = useState<string | null>(null);
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="press flex h-8 items-center gap-1.5 rounded-full px-2.5 text-meta font-medium text-text-3 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid pointer-coarse:h-11"
      >
        <IconArchive size={14} />
        {t("webWiki.archiv", { count })}
      </button>
      <Dialog
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          setArmed(null);
        }}
        title={t("webWiki.archiv2")}
      >
        {entries.length > 0 && (
          <p className="px-6 pt-3 text-[12.5px] text-text-3">
            {t("webWiki.archiveDeleteHint")}
          </p>
        )}
        <ul className="scroll-fade flex flex-col overflow-y-auto overscroll-contain px-3 pt-3 pb-4">
          {entries.map(({ doc, children }) => (
            <li
              key={doc.id}
              className="flex min-h-14 items-center gap-3 rounded-[14px] px-3 py-2"
            >
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[14.5px] font-medium text-text">
                  {doc.title || t("webWiki.ohneTitel")}
                </span>
                <span className="block truncate text-[12.5px] text-text-3">
                  {(doc.project && bySlug.get(doc.project)?.name) ||
                    t("webWiki.allgemein")}
                  {children > 0 && t("webWiki.mit", { children })}
                  {t("webWiki.archiviert")}
                  <span suppressHydrationWarning>
                    {timeAgo(
                      new Date(parseTime(doc.archivedAt ?? "")).toISOString(),
                      undefined,
                      language,
                    )}
                  </span>
                </span>
              </span>
              <Button
                size="sm"
                variant={armed === doc.slug ? "danger" : "ghost"}
                disabled={busy !== null}
                onBlur={() =>
                  setArmed((slug) => (slug === doc.slug ? null : slug))
                }
                onClick={async () => {
                  if (armed !== doc.slug) {
                    setArmed(doc.slug);
                    return;
                  }
                  setArmed(null);
                  setBusy(`delete:${doc.slug}`);
                  await actions.deletePage(
                    doc.slug,
                    doc.title || t("webWiki.ohneTitel"),
                  );
                  setBusy(null);
                }}
              >
                {busy === `delete:${doc.slug}`
                  ? t("webWiki.loeschtGerade")
                  : armed === doc.slug
                    ? t("webWiki.endgueltigLoeschen")
                    : t("webWiki.loeschen")}
              </Button>
              <Button
                size="sm"
                disabled={busy !== null}
                onClick={async () => {
                  setArmed(null);
                  setBusy(doc.slug);
                  await actions.restorePage(doc.slug);
                  setBusy(null);
                }}
              >
                {busy === doc.slug
                  ? t("webWiki.stelltHer")
                  : t("webWiki.wiederherstellen")}
              </Button>
            </li>
          ))}
        </ul>
      </Dialog>
    </>
  );
}
