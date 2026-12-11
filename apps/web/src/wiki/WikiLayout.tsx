import { Drawer } from "@base-ui/react/drawer";
import { type ReactNode, useRef, useState } from "react";
import { useT } from "../i18n";
import { useScope, useShortcut } from "../keyboard/registry";
import { useShell } from "../shell/shell-state";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { IconSidebar } from "../ui/icons";
import { Tooltip } from "../ui/Tooltip";
import { useWikiActions } from "./actions";
import { DocTree, useSections } from "./DocTree";
import { setTreeHidden, useTreeHidden, useWide } from "./layout-state";

/**
 * The wiki frame: the Seitenbaum docked left of the page from 1200 px (it
 * can be hidden), a drawer from the left below that. `N` makes a new page
 * (in the open page's project), `/` searches the wiki.
 */
export function WikiLayout({
  current,
  children,
}: {
  current?: string;
  children: (treeButton: ReactNode) => ReactNode;
}) {
  const t = useT();
  const searchRef = useRef<HTMLInputElement>(null);
  const [drawer, setDrawer] = useState(false);
  const shell = useShell();
  const wide = useWide();
  const hidden = useTreeHidden();
  const actions = useWikiActions();
  const { docs } = useSections();
  const docked = wide && !hidden;
  useScope("modal", drawer);

  useShortcut("search", () => {
    const field = searchRef.current;
    if (field && field.offsetParent !== null) field.focus();
    else if (!wide) setDrawer(true);
    else shell.setPaletteOpen(true);
  });
  const open = docs.find((doc) => doc.slug === current);
  useShortcut("wiki.new", () => {
    void actions.create({ project: open?.project ?? null });
  });

  const treeButton = (
    <Tooltip
      content={
        hidden && wide ? t("webWiki.seitenbaumZeigen") : t("webWiki.seitenbaum")
      }
    >
      <Button
        variant="ghost"
        square
        aria-label={t("webWiki.seitenbaum")}
        icon={<IconSidebar />}
        onClick={() =>
          hidden && wide ? setTreeHidden(false) : setDrawer(true)
        }
        className={cx(!hidden && "min-[1200px]:hidden")}
      />
    </Tooltip>
  );

  return (
    <div className="flex min-h-full">
      {docked && (
        <aside
          aria-label={t("webWiki.seitenbaum")}
          className="sticky top-0 flex h-dvh w-[264px] shrink-0 flex-col border-r border-line bg-lane pt-4 max-[1199px]:hidden"
        >
          <DocTree
            current={current}
            searchRef={searchRef}
            footer={
              <Tooltip content={t("webWiki.seitenbaumAusblenden")}>
                <button
                  type="button"
                  aria-label={t("webWiki.seitenbaumAusblenden")}
                  onClick={() => setTreeHidden(true)}
                  className="press flex size-8 items-center justify-center rounded-full text-text-3 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid"
                >
                  <IconSidebar size={16} />
                </button>
              </Tooltip>
            }
          />
        </aside>
      )}
      <div className="@container min-w-0 flex-1">{children(treeButton)}</div>
      <Drawer.Root open={drawer} onOpenChange={setDrawer} swipeDirection="left">
        <Drawer.Portal>
          <Drawer.Backdrop className="fixed inset-0 z-40 bg-scrim/60 opacity-[calc(1-var(--drawer-swipe-progress,0))] transition-opacity duration-300 data-[ending-style]:opacity-0 data-[starting-style]:opacity-0 data-[swiping]:duration-0 motion-reduce:transition-none" />
          <Drawer.Viewport className="fixed inset-0 z-40 flex p-2">
            <Drawer.Popup className="phone-sheet glass-sheet rim relative flex h-full w-[320px] max-w-[88vw] flex-col overflow-hidden rounded-[26px] bg-sheet pt-[calc(16px+var(--safe-top))] pb-[var(--safe-bottom)] outline-none [transform:translateX(var(--drawer-swipe-movement-x,0px))] transition-transform duration-[420ms] ease-[var(--ease-out)] data-[ending-style]:[transform:translateX(calc(-100%-16px))] data-[ending-style]:duration-[240ms] data-[starting-style]:[transform:translateX(calc(-100%-16px))] data-[swiping]:duration-0 motion-reduce:transition-none">
              <Drawer.Title className="sr-only">
                {t("webWiki.seitenbaum")}
              </Drawer.Title>
              <DocTree current={current} onNavigate={() => setDrawer(false)} />
            </Drawer.Popup>
          </Drawer.Viewport>
        </Drawer.Portal>
      </Drawer.Root>
    </div>
  );
}
