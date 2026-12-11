import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery, opWithEvents } from "../lib/api";
import { useActors } from "../shell/data";
import { timeAgo } from "../tasks/model";
import { ActorName } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { Sheet, SheetClose } from "../ui/Dialog";
import { IconClose } from "../ui/icons";
import { toast, undoToast } from "../ui/Toast";
import { docQuery, historyQuery } from "./actions";
import { type DocDetail, type DocVersion, editedAt, parseTime } from "./model";

/** An older version shown read-only in place of the editor. */
export type VersionPreview = DocVersion & { bodyMd: string };

/**
 * Restores a version: saves pending edits first, writes the old text as a new
 * version (so it can be undone like any other edit), offers undo.
 */
export function useRestoreVersion({
  slug,
  beforeRestore,
  onRestored,
}: {
  slug: string;
  beforeRestore: () => Promise<boolean>;
  onRestored: (doc: DocDetail) => void;
}) {
  const t = useT();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const refreshHistory = (docId: string) => {
    void client.invalidateQueries({ queryKey: historyQuery(slug).queryKey });
    void client.invalidateQueries({
      queryKey: opKey("history.list", {
        entity: "doc",
        entityId: docId,
        limit: 500,
      }),
    });
    void client.invalidateQueries({ queryKey: opKey("doc.list") });
  };
  const undo = async (docId: string, events: string[]) => {
    try {
      for (const id of [...events].reverse())
        await op("history.revert", { id });
      toast(t("webWiki.rueckgaengigGemacht"));
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      void client.invalidateQueries({ queryKey: docQuery(slug).queryKey });
      refreshHistory(docId);
    }
  };
  const restore = async (id: string) => {
    setBusy(true);
    try {
      if (!(await beforeRestore())) return false;
      const { data: doc, events } = await opWithEvents("doc.restore", {
        slug,
        version: id,
      });
      const detail = await op("doc.get", { slug });
      client.setQueryData(docQuery(slug).queryKey, detail);
      onRestored(detail);
      refreshHistory(doc.id);
      if (events.length)
        undoToast(
          t("webWiki.versionWiederhergestellt"),
          () => void undo(doc.id, events),
        );
      return true;
    } catch (error) {
      toast.error(errorText(error));
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { restore, busy };
}

/**
 * Every saved version of a document, newest first. Choosing an older one
 * shows its text in the reading column, where it can be restored.
 */
export function History({
  open,
  onOpenChange,
  slug,
  onPreview,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  slug: string;
  onPreview: (version: VersionPreview) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  const { byHandle } = useActors();
  const { data: versions } = useQuery({ ...historyQuery(slug), enabled: open });
  const [loading, setLoading] = useState<string | null>(null);

  const preview = async (version: DocVersion) => {
    setLoading(version.id);
    try {
      const saved = await client.query(
        opQuery("doc.version", { slug, version: version.id }),
      );
      onPreview({ ...version, title: saved.title, bodyMd: saved.bodyMd });
      onOpenChange(false);
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setLoading(null);
    }
  };

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title={t("webWiki.versionen")}
    >
      <div className="flex h-[60px] shrink-0 items-center justify-between px-6 max-sm:h-14">
        <h2 className="text-panel font-semibold">{t("webWiki.versionen")}</h2>
        <SheetClose
          render={
            <Button
              variant="ghost"
              square
              aria-label={t("common.close")}
              icon={<IconClose />}
            />
          }
        />
      </div>
      <ol className="scroll-fade flex-1 overflow-y-auto overscroll-contain px-3 py-3">
        {versions?.map((version, index) => {
          const actor = byHandle.get(version.actor);
          const current = index === 0;
          const content = (
            <>
              <span
                aria-hidden="true"
                className={
                  current
                    ? "size-2.5 shrink-0 rounded-full bg-strom shadow-[0_0_10px_rgb(111_157_255/0.8)]"
                    : "size-2.5 shrink-0 rounded-full border border-contrast/35"
                }
              />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[14.5px] font-medium text-text">
                  <time
                    dateTime={new Date(parseTime(version.at)).toISOString()}
                    title={editedAt(version.at, language)}
                    suppressHydrationWarning
                  >
                    {timeAgo(
                      new Date(parseTime(version.at)).toISOString(),
                      undefined,
                      language,
                    )}
                  </time>
                  {current && (
                    <span className="text-text-3"> {t("webWiki.aktuell")}</span>
                  )}
                </span>
                <span className="block truncate text-[12.5px] text-text-2">
                  {actor ? <ActorName actor={actor} /> : `@${version.actor}`}
                  {version.title && <span> · {version.title}</span>}
                </span>
              </span>
              {loading === version.id && (
                <span className="shrink-0 text-[12px] text-text-3">
                  {t("webWiki.laedt")}
                </span>
              )}
            </>
          );
          return (
            <li key={version.id}>
              {current ? (
                <div className="glass-lit flex min-h-14 items-center gap-3 rounded-[14px] px-3 py-2">
                  {content}
                </div>
              ) : (
                <button
                  type="button"
                  disabled={loading !== null}
                  onClick={() => void preview(version)}
                  className="flex min-h-14 w-full items-center gap-3 rounded-[14px] px-3 py-2 text-left outline-none transition-colors duration-150 hover-fine:bg-fill-1 focus-visible:outline-solid"
                >
                  {content}
                </button>
              )}
            </li>
          );
        })}
        {versions?.length === 0 && (
          <li className="px-3 py-8 text-center text-meta text-text-3">
            {t("webWiki.nochKeineVersionen")}
          </li>
        )}
      </ol>
    </Sheet>
  );
}
