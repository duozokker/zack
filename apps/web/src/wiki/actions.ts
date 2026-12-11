import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import type { OpInput } from "@zack/core";
import { t as message } from "@zack/i18n";
import { useMemo } from "react";
import { offerUndo, revertEvents } from "../history/undo";
import { type Translate, useT } from "../i18n";
import {
  ApiError,
  errorText,
  op,
  opKey,
  opQuery,
  opWithEvents,
} from "../lib/api";
import { copyTick, playSound } from "../settings/sound";
import { useWorkspaceLanguage } from "../shell/data";
import { toast } from "../ui/Toast";
import {
  type DocItem,
  freeSlug,
  newDocTitleKey,
  subtree,
  type TreeNode,
} from "./model";

export const docsQuery = opQuery("doc.list", { limit: 500 });
export const docQuery = (slug: string) => opQuery("doc.get", { slug });
export const historyQuery = (slug: string) =>
  opQuery("doc.history", { slug, limit: 50 });
export const backlinksQuery = (slug: string) =>
  opQuery("doc.backlinks", { slug });

/** Where a dragged or keyboard-moved page should land. */
export type Target =
  | { kind: "inside"; parent: TreeNode }
  | { kind: "before" | "after"; sibling: TreeNode }
  | { kind: "section"; project: string | null };

/** Where focus goes once a page created here has opened. */
let pendingFocus: { slug: string; target: "title" | "body" } | null = null;
/** For the page: whether to focus its title or body on open. */
export function takeDocFocus(slug: string) {
  if (pendingFocus?.slug !== slug) return null;
  const { target } = pendingFocus;
  pendingFocus = null;
  return target;
}

/**
 * Pages created in this tab whose address still comes from the placeholder
 * title. Their first real title becomes the address, unless the address was
 * handed out before (copied or linked): then it stays.
 */
const fresh = new Set<string>();
/** The tree's Archiv list (`archiveQuery` in Archive.tsx). */
const archiveKey = opKey("doc.list", { limit: 500, archived: true });
export function isFresh(slug: string) {
  return fresh.has(slug);
}
export function settleFresh(slug: string) {
  fresh.delete(slug);
}

/**
 * The open page's check before it is left: saves what is pending, says
 * false (and why) while a draft is not on the server.
 */
let leaveOpenPage: (() => Promise<boolean>) | null = null;
export function registerOpenPage(leave: () => Promise<boolean>) {
  leaveOpenPage = leave;
  return () => {
    if (leaveOpenPage === leave) leaveOpenPage = null;
  };
}

/** The page's address in the workspace, for "Link kopieren"; it stays. */
export function pageUrl(slug: string) {
  settleFresh(slug);
  return `${window.location.origin}/wiki/${slug}`;
}

export async function copyText(text: string, done: string, t: Translate) {
  try {
    await navigator.clipboard.writeText(text);
    copyTick();
    toast(done);
  } catch {
    playSound("error");
    toast.error(t("webWiki.kopierenGingNichtMarkiere"));
  }
}

/** Saves the Markdown as `<slug>.md`. */
export function downloadMarkdown(
  slug: string,
  title: string,
  markdown: string,
) {
  const blob = new Blob([`# ${title}\n\n${markdown}\n`], {
    type: "text/markdown;charset=utf-8",
  });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${slug}.md`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** Every write on the wiki tree, with optimistic list updates and undo. */
export function useWikiActions() {
  const t = useT();
  const newDocTitle = message(useWorkspaceLanguage(), newDocTitleKey);
  const client = useQueryClient();
  const navigate = useNavigate();
  return useMemo(() => {
    const refresh = () =>
      client.invalidateQueries({ queryKey: opKey("doc.list") });
    const patchList = (update: (docs: DocItem[]) => DocItem[]) => {
      const previous = client.getQueryData(docsQuery.queryKey);
      if (previous) client.setQueryData(docsQuery.queryKey, update(previous));
      return () => client.setQueryData(docsQuery.queryKey, previous);
    };

    /**
     * Creates a page and opens it with its title selected. With
     * `open: false` it only creates it (a link to it is written first).
     */
    const create = async ({
      title = newDocTitle,
      parent,
      project,
      open = true,
    }: {
      title?: string;
      parent?: Pick<DocItem, "slug" | "project"> | null;
      project?: string | null;
      open?: boolean;
    } = {}) => {
      const slugTitle = title === newDocTitle ? "neue-seite" : title;
      const docs = client.getQueryData(docsQuery.queryKey) ?? [];
      const taken = new Set(docs.map((doc) => doc.slug));
      const parentId = parent
        ? docs.find((doc) => doc.slug === parent.slug)?.id
        : null;
      // At the end of its siblings, like the tree shows it.
      const sort = Math.max(
        0,
        ...docs
          .filter((doc) =>
            parent
              ? doc.parentId === parentId
              : !doc.parentId && doc.project === (project ?? null),
          )
          .map((doc) => doc.sort + 10),
      );
      for (let attempt = 0; attempt < 4; attempt++) {
        // Archived pages keep their address: a clash tries the next number.
        const slug =
          attempt < 3
            ? freeSlug(slugTitle, taken)
            : `${freeSlug(slugTitle, taken)}-${Math.random().toString(36).slice(2, 6)}`;
        try {
          const doc = await op("doc.create", {
            slug,
            title,
            bodyMd: "",
            parent: parent?.slug ?? null,
            project: parent ? undefined : (project ?? null),
            sort,
          });
          void client.invalidateQueries({
            queryKey: docQuery(doc.slug).queryKey,
          });
          await refresh();
          if (!open) return doc;
          if (title === newDocTitle) fresh.add(doc.slug);
          pendingFocus = {
            slug: doc.slug,
            target: title === newDocTitle ? "title" : "body",
          };
          await navigate({ to: "/wiki/$slug", params: { slug: doc.slug } });
          return doc;
        } catch (error) {
          // Only a taken slug is worth another try; any other refusal is shown.
          if (
            error instanceof ApiError &&
            error.code === "conflict" &&
            // i18n-ignore: protocol error prefixes used for conflict retries
            (error.message.startsWith("Wiki slug") ||
              // i18n-ignore: generic legacy protocol error prefix
              error.message.startsWith("A record already uses"))
          ) {
            taken.add(slug);
            continue;
          }
          toast.error(errorText(error));
          return;
        }
      }
      toast.error(t("webWiki.dieSeiteLiessSich"));
    };

    const move = async (node: TreeNode, target: Target, dropped = false) => {
      if (
        target.kind === "inside" &&
        subtree(node).some((n) => n.id === target.parent.id)
      )
        return;
      if (
        (target.kind === "before" || target.kind === "after") &&
        subtree(node).some((n) => n.id === target.sibling.id)
      )
        return;
      const input: OpInput<"doc.move"> =
        target.kind === "inside"
          ? { slug: node.slug, parent: target.parent.slug }
          : target.kind === "section"
            ? { slug: node.slug, parent: null, project: target.project }
            : { slug: node.slug, [target.kind]: target.sibling.slug };
      // Optimistic: the page appears where it lands right away.
      const restore = patchList((list) => {
        const rest = list.filter((doc) => doc.id !== node.id);
        const moved =
          rest.length < list.length
            ? list.find((d) => d.id === node.id)
            : undefined;
        if (!moved) return list;
        if (target.kind === "inside")
          return [
            ...rest,
            {
              ...moved,
              parentId: target.parent.id,
              project: target.parent.project,
            },
          ];
        if (target.kind === "section")
          return [
            ...rest,
            { ...moved, parentId: null, project: target.project },
          ];
        const index = rest.findIndex((doc) => doc.id === target.sibling.id);
        const placed = {
          ...moved,
          parentId: target.sibling.parentId,
          project: target.sibling.project,
          sort: target.sibling.sort,
        };
        rest.splice(target.kind === "before" ? index : index + 1, 0, placed);
        // Keep the list order: equal sorts fall back to list position.
        return rest.map((doc, i) => ({ ...doc, sort: i }));
      });
      try {
        const { events } = await opWithEvents("doc.move", input);
        if (dropped) playSound("drop");
        offerUndo(t("webWiki.pageMoved", { title: node.title }), async () => {
          await revertEvents(events);
          await refresh();
        });
      } catch (error) {
        restore();
        if (dropped) playSound("error");
        toast.error(errorText(error));
      } finally {
        void refresh();
      }
    };

    const archive = async (
      node: Pick<TreeNode, "id" | "slug" | "title" | "children">,
      current?: string,
    ) => {
      const docs = subtree(node as TreeNode);
      const ids = new Set(docs.map((doc) => doc.id));
      if (current && docs.some((doc) => doc.slug === current)) {
        // The open page goes too: only once its draft is on the server.
        if (leaveOpenPage && !(await leaveOpenPage())) return;
        void navigate({ to: "/wiki" });
      }
      const restore = patchList((list) =>
        list.filter((doc) => !ids.has(doc.id)),
      );
      try {
        await op("doc.archive", { slug: node.slug, children: true });
        offerUndo(
          docs.length > 1
            ? t("webWiki.treeArchived", {
                title: node.title,
                count: docs.length - 1,
              })
            : t("webWiki.pageArchived", { title: node.title }),
          async () => {
            await op("doc.restore", { slug: node.slug });
            await refresh();
          },
        );
      } catch (error) {
        restore();
        toast.error(errorText(error));
      } finally {
        void refresh();
      }
    };

    /**
     * Deletes an archived page for good, with its subpages and versions
     * (`doc.delete`). The toast's undo reverts the delete's one event.
     */
    const deletePage = async (slug: string, title: string) => {
      try {
        const result = await op("doc.delete", { slug, children: true });
        const eventId = result.eventId;
        if (eventId)
          offerUndo(t("webWiki.pageDeleted", { title }), async () => {
            await op("history.revert", { id: eventId });
            await refresh();
            void client.invalidateQueries({ queryKey: archiveKey });
          });
        else toast(t("webWiki.pageDeleted", { title }));
      } catch (error) {
        toast.error(errorText(error));
      } finally {
        void refresh();
        void client.invalidateQueries({ queryKey: archiveKey });
      }
    };

    /** Brings an archived page back with the subpages archived with it. */
    const restorePage = async (slug: string) => {
      try {
        await op("doc.restore", { slug });
        toast(t("webWiki.wiederhergestellt"));
      } catch (error) {
        toast.error(errorText(error));
      } finally {
        void refresh();
        void client.invalidateQueries({ queryKey: archiveKey });
      }
    };

    const setPinned = async (
      doc: Pick<DocItem, "slug" | "title">,
      pinned: boolean,
    ) => {
      const at = pinned ? new Date().toISOString() : null;
      const restore = patchList((list) =>
        list.map((d) => (d.slug === doc.slug ? { ...d, pinnedAt: at } : d)),
      );
      const detail = client.getQueryData(docQuery(doc.slug).queryKey);
      if (detail)
        client.setQueryData(docQuery(doc.slug).queryKey, {
          ...detail,
          pinnedAt: at,
        });
      try {
        await op("doc.pin", { slug: doc.slug, pinned });
        toast(
          pinned
            ? t("webWiki.pagePinned", { title: doc.title })
            : t("webWiki.pageUnpinned", { title: doc.title }),
        );
      } catch (error) {
        restore();
        toast.error(errorText(error));
      } finally {
        void refresh();
        void client.invalidateQueries({
          queryKey: docQuery(doc.slug).queryKey,
        });
      }
    };

    return {
      create,
      move,
      archive,
      restorePage,
      deletePage,
      setPinned,
      refresh,
    };
  }, [client, navigate, newDocTitle, t]);
}
