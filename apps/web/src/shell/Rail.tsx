import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { useSignOut } from "../lib/auth-client";
import { buildLabel } from "../lib/build-info";
import {
  desktopDownloadLabel,
  getDesktopRelease,
  useDesktopPlatform,
} from "../lib/desktop-release";
import { openSettings } from "../settings/Settings";
import { copyVersion } from "../settings/VersionLine";
import { tierKey } from "../tasks/labels";
import { type Project, tiers } from "../tasks/model";
import {
  dropClass,
  type TaskDrop,
  useDragAutoScroll,
  useTaskDrop,
} from "../tasks/task-drag";
import { ShellTimer } from "../time/Timer";
import { ActorName, Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { cx } from "../ui/cx";
import {
  IconChevron,
  IconCopy,
  IconDownload,
  IconKeyboard,
  IconLogout,
  IconMore,
  IconPlus,
  IconSearch,
  IconSettings,
  IconSidebar,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { Menu } from "../ui/Menu";
import { Tooltip } from "../ui/Tooltip";
import { Wordmark } from "../ui/Wordmark";
import { usePlaceVisible } from "./areas";
import { shellQueries, useInboxCount, useMe, useProjects } from "./data";
import { type NavItem, navGroups } from "./nav";
import { useNewTask } from "./new-task";
import { tiersScript, useClosedTiers } from "./rail-tiers";
import { useShell } from "./shell-state";

export function toggleRail() {
  const root = document.documentElement;
  const collapsed = root.dataset.rail !== "collapsed";
  if (collapsed) root.dataset.rail = "collapsed";
  else delete root.dataset.rail;
  try {
    localStorage.setItem("zack.rail", collapsed ? "collapsed" : "expanded");
  } catch {
    // Storage can be unavailable (private mode); the toggle still works.
  }
}

/** A destination. The current one is a lit strip of glass. */
const itemClass =
  "group/item relative flex h-8 shrink-0 items-center short:h-7 gap-[11px] rounded-[10px] px-2.5 text-[14.5px] font-medium text-contrast/90 outline-none transition-[background-color] duration-150 ease-out hover-fine:bg-fill-2 active:bg-fill-1 focus-visible:outline-solid data-[status=active]:text-contrast data-[status=active]:glass-lit rail-collapsed:w-10 rail-collapsed:justify-center rail-collapsed:px-0 pointer-coarse:h-11 pointer-coarse:text-lede";

/** Destinations a task can be dropped on: the same as P, B and the pinboard. */
const taskDrops: Partial<Record<NavItem["to"], TaskDrop>> = {
  "/": { kind: "today" },
  "/backlog": { kind: "backlog" },
  "/pinnwand": { kind: "pinboard" },
};

function NavLink({ item, count }: { item: NavItem; count?: number }) {
  const t = useT();
  const Icon = item.icon;
  const drop = useTaskDrop<HTMLAnchorElement>(taskDrops[item.to] ?? null);
  const link = (
    <Link
      ref={drop.ref}
      to={item.to}
      activeOptions={{ exact: item.to === "/" }}
      className={cx(itemClass, dropClass[drop.phase])}
    >
      <Icon
        size={17}
        className="shrink-0 opacity-85 group-data-[status=active]/item:opacity-100"
      />
      <span className="flex-1 truncate rail-collapsed:sr-only">
        {t(item.label)}
      </span>
      {count ? (
        <span className="chrome-face tabular flex h-5 min-w-[22px] items-center justify-center rounded-full px-1.5 text-[12px] font-bold rail-collapsed:absolute rail-collapsed:-top-0.5 rail-collapsed:-right-0.5 rail-collapsed:h-4 rail-collapsed:min-w-4 rail-collapsed:px-1 rail-collapsed:text-[10px]">
          {count}
          <span className="sr-only"> {t("shell.unread")}</span>
        </span>
      ) : null}
    </Link>
  );
  return (
    <Tooltip
      content={
        item.hint ? (
          <span className="flex flex-col gap-0.5">
            <span className="font-semibold">{t(item.label)}</span>
            <span className="font-normal text-text-2">{t(item.hint)}</span>
          </span>
        ) : (
          t(item.label)
        )
      }
      shortcut={item.shortcut}
      side="right"
    >
      {link}
    </Tooltip>
  );
}

function ProjectLink({
  project,
  parent,
}: {
  project: Project;
  parent?: Project;
}) {
  const t = useT();
  const { hue } = useProjects();
  const focus =
    project.tier === "produkt" && project.focus === "sales"
      ? t("labels.sideSales")
      : null;
  const drop = useTaskDrop<HTMLAnchorElement>({
    kind: "project",
    slug: project.slug,
    name: project.name,
  });
  return (
    <Link
      ref={drop.ref}
      to="/projekte/$slug"
      params={{ slug: project.slug }}
      className={cx(
        itemClass,
        dropClass[drop.phase],
        parent
          ? "h-7 gap-2.5 pl-[30px] text-[14px] font-normal text-contrast/80"
          : "h-[30px] gap-3 pl-3.5",
      )}
      title={focus ? `Fokus: ${focus}` : undefined}
    >
      <Bead
        hue={hue(project.slug)}
        size={parent ? 7 : undefined}
        className="mx-px"
      />
      <span className="flex-1 truncate">{project.name}</span>
      {focus && (
        <span className="shrink-0 text-[11.5px] font-semibold text-text-2">
          {focus}
        </span>
      )}
    </Link>
  );
}

/**
 * The projects that were there when the rail first had them. A project
 * created or restored later rises into place, so you see where it went.
 */
function useKnownProjects() {
  const { data } = useQuery(shellQueries.projects);
  const [known, setKnown] = useState(() =>
    data ? new Set(data.map((p) => p.slug)) : null,
  );
  useEffect(() => {
    if (data && !known) setKnown(new Set(data.map((p) => p.slug)));
  }, [data, known]);
  return (slug: string) => known !== null && !known.has(slug);
}

/**
 * The projects under the "Projekte" entry, by area. It scrolls inside its
 * own bounded region, so the destinations below never leave the screen, and
 * each area folds (remembered per person, see `rail-tiers`). It keeps room
 * for about six projects (they are drop targets for tasks); below that the
 * whole list scrolls instead. It scrolls by itself while a task is held at
 * its edge.
 */
function ProjectTree({ inDrawer }: { inDrawer: boolean }) {
  const t = useT();
  const { tree } = useProjects();
  const me = useMe();
  const arrived = useKnownProjects();
  const { closed, toggle } = useClosedTiers(me.id);
  const more = useMoreBelow(keepRoom);
  useDragAutoScroll(more.ref);
  return (
    <div
      ref={more.ref}
      data-more={more.below || undefined}
      className="no-scrollbar flex min-h-0 flex-col overflow-y-auto overscroll-contain pb-1 pl-3 [--fade:32px] data-more:fade-bottom rail-collapsed:hidden"
    >
      {/* The server's first paint needs it; the phone's sheet mounts on the client, where React refuses a script. */}
      {!inDrawer && (
        // biome-ignore lint/security/noDangerouslySetInnerHtml: inline script; the only value is the actor id, JSON-encoded
        <script dangerouslySetInnerHTML={{ __html: tiersScript(me.id) }} />
      )}
      {tiers.map((tier) => {
        const roots = tree(tier);
        if (!roots.length) return null;
        const open = !closed.includes(tier);
        return (
          <section key={tier} aria-label={t(tierKey[tier])}>
            <h3 className="mt-1.5 short:mt-0.5">
              <button
                type="button"
                data-tier-toggle={tier}
                aria-expanded={open}
                onClick={() => toggle(tier)}
                className="flex h-6 w-full items-center gap-1 rounded-[8px] short:h-5 px-2.5 text-left text-[12px] font-medium text-text-3 outline-none hover-fine:text-text focus-visible:outline-solid pointer-coarse:h-9"
              >
                <IconChevron
                  size={11}
                  className="-ml-1 shrink-0 rotate-90 transition-[rotate] duration-150"
                />
                {t(tierKey[tier])}
              </button>
            </h3>
            <ul data-tier-list={tier} className="flex flex-col">
              {roots.map((project) => (
                // Keyed by slug: the optimistic row and the saved one are the
                // same row, so it rises in once.
                <li
                  key={project.slug}
                  className={cx(arrived(project.slug) && "rise-in")}
                >
                  <ProjectLink project={project} />
                  {project.children.length > 0 && (
                    <ul className="flex flex-col">
                      {project.children.map((child) => (
                        <li
                          key={child.slug}
                          className={cx(arrived(child.slug) && "rise-in")}
                        >
                          <ProjectLink project={child} parent={project} />
                        </li>
                      ))}
                    </ul>
                  )}
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}

function CurrentUser() {
  const t = useT();
  const me = useMe();
  const signOut = useSignOut();
  const navigate = useNavigate();
  const { setHelpOpen } = useShell();
  const [menuOpen, setMenuOpen] = useState(false);
  const platform = useDesktopPlatform();
  const { data: release } = useQuery({
    queryKey: ["desktop-release"],
    queryFn: () => getDesktopRelease(),
    enabled: menuOpen && platform !== null,
  });
  const language = useLanguage();
  const version = platform ? release?.platforms[platform]?.version : undefined;
  return (
    <Menu
      align="start"
      label={t("shell.account")}
      onOpenChange={setMenuOpen}
      trigger={
        <button
          type="button"
          className="flex w-full items-center gap-[11px] rounded-control p-2 short:py-1 text-left outline-none transition-colors duration-150 hover-fine:bg-fill-1 focus-visible:outline-solid data-[popup-open]:bg-fill-2 rail-collapsed:justify-center rail-collapsed:px-0"
        >
          <Avatar actor={me} me size="md" />
          <span className="min-w-0 flex-1 truncate text-[14.5px] font-medium text-text rail-collapsed:sr-only">
            <ActorName actor={me} />
          </span>
          <IconMore className="shrink-0 text-text-2 rail-collapsed:hidden" />
        </button>
      }
      items={[
        {
          id: "desktop-download",
          label: desktopDownloadLabel(version, language),
          icon: <IconDownload />,
          onSelect: () => void navigate({ to: "/desktop-app" }),
        },
        {
          label: t("shell.settings"),
          icon: <IconSettings />,
          onSelect: openSettings,
        },
        {
          label: t("shell.shortcuts"),
          icon: <IconKeyboard />,
          shortcut: "help",
          onSelect: () => setHelpOpen(true),
        },
        "separator",
        {
          label: t("shell.signOut"),
          icon: <IconLogout />,
          onSelect: signOut,
        },
        "separator",
        {
          label: `Zack ${buildLabel}`,
          icon: <IconCopy />,
          onSelect: () => void copyVersion(t),
        },
      ]}
    />
  );
}

/**
 * "Neue Aufgabe" on pages that are for reading: the same chrome orb as the
 * floating pill, parked in the rail so it never lies over content.
 */
/**
 * "Neue Aufgabe" on a wide screen: always here, at the foot of the rail,
 * outside the scrolling list, so it never covers a row (on a phone it is the
 * orb beside the dock). The composer opens at the bottom of the work surface.
 */
function RailNewTask() {
  const t = useT();
  const newTask = useNewTask();
  return (
    <Tooltip content={t("shell.newTask")} shortcut="newTask" side="right">
      <button
        type="button"
        data-sound="press"
        onClick={newTask}
        aria-label={t("shell.newTask")}
        className="press group mt-2 flex h-[46px] short:h-10 w-full shrink-0 items-center gap-2.5 rounded-full bg-control pr-3 pl-[5px] text-left shadow-[inset_0_1px_0_rgb(255_255_255/0.14),inset_0_0_0_1px_rgb(255_255_255/0.07)] outline-none transition-[background-color] duration-150 hover-fine:bg-control-hover focus-visible:outline-solid rail-collapsed:size-[46px] rail-collapsed:justify-center rail-collapsed:px-0"
      >
        <span className="chrome-orb grid size-9 shrink-0 place-items-center rounded-full transition-[filter] duration-150 group-hover:brightness-[1.08]">
          <IconPlus size={17} strokeWidth={1.8} />
        </span>
        <span className="flex-1 truncate text-[14.5px] font-medium text-contrast/90 rail-collapsed:sr-only">
          {t("shell.newTask")}
        </span>
        <Kbd shortcut="newTask" className="rail-collapsed:hidden" />
      </button>
    </Tooltip>
  );
}

/** Room for about six projects: the tree's group never shrinks below it. */
const TREE_ROOM = 236;
function keepRoom(tree: HTMLElement) {
  const group = tree.closest("section");
  if (!group) return;
  // A hidden tree (the collapsed rail) needs no room.
  if (!tree.getClientRects().length) {
    group.style.minHeight = "";
    return;
  }
  // The group's own content without the tree, not its height: that is held
  // up by the minimum set here before, also after tiers were closed.
  const box = getComputedStyle(group);
  let rest =
    Number.parseFloat(box.paddingTop) +
    Number.parseFloat(box.paddingBottom) +
    Number.parseFloat(box.borderTopWidth) +
    Number.parseFloat(box.borderBottomWidth) -
    tree.offsetHeight;
  for (const child of group.children) {
    const margin = getComputedStyle(child);
    rest +=
      child.getBoundingClientRect().height +
      Number.parseFloat(margin.marginTop) +
      Number.parseFloat(margin.marginBottom);
  }
  group.style.minHeight = `${rest + Math.min(tree.scrollHeight, TREE_ROOM)}px`;
}

/**
 * Whether a scroll area hides content below its bottom edge. The rail hides
 * its scrollbar, so a fade says that Verlauf and Agents are further down
 * when the project tree pushes them out of view.
 */
function useMoreBelow(onMeasure?: (element: HTMLElement) => void) {
  const ref = useRef<HTMLDivElement>(null);
  const [below, setBelow] = useState(false);
  const measured = useRef(onMeasure);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const measure = () => {
      measured.current?.(element);
      setBelow(
        element.scrollHeight - element.scrollTop - element.clientHeight > 4,
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    for (const child of element.children) observer.observe(child);
    element.addEventListener("scroll", measure, { passive: true });
    return () => {
      observer.disconnect();
      element.removeEventListener("scroll", measure);
    };
  }, []);
  return { ref, below };
}

/** The left rail: wordmark, search, destinations, projects by tier, current user. */
export function Rail({
  inDrawer = false,
  onTimer,
}: {
  inDrawer?: boolean;
  onTimer?: () => void;
}) {
  const visible = usePlaceVisible();
  const t = useT();
  const { setPaletteOpen } = useShell();
  const inbox = useInboxCount();
  const list = useMoreBelow();
  useDragAutoScroll(list.ref);
  return (
    <nav
      aria-label={t("shell.mainNavigation")}
      data-rail-expanded={inDrawer ? "" : undefined}
      className={cx(
        "flex flex-col px-3 pb-3",
        inDrawer
          ? "pt-1"
          : "h-full w-[240px] pt-3.5 short:pt-1.5 rail-collapsed:w-16 rail-collapsed:items-center rail-collapsed:px-2",
      )}
    >
      {!inDrawer && (
        <div className="flex items-center justify-between px-1.5 pt-3 pb-4 short:pb-2.5 rail-collapsed:flex-col rail-collapsed:gap-3 rail-collapsed:px-0 rail-collapsed:pt-1">
          <Link
            to="/"
            aria-label={t("shell.homeLabel")}
            className="rounded-[6px] outline-none focus-visible:outline-solid"
          >
            <Wordmark height={28} className="rail-collapsed:hidden" />
            <Wordmark
              mark
              height={24}
              className="hidden rail-collapsed:block"
            />
          </Link>
          <Tooltip content={t("shell.sidebar")} shortcut="rail" side="right">
            <button
              type="button"
              onClick={toggleRail}
              aria-label={t("shell.sidebarToggle")}
              className="flex size-8 items-center justify-center rounded-[10px] text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid active:scale-[0.92]"
            >
              <IconSidebar />
            </button>
          </Tooltip>
        </div>
      )}

      <button
        type="button"
        onClick={() => setPaletteOpen(true)}
        aria-label={t("shell.searchAndCommands")}
        className="well mb-3 flex h-[34px] short:mb-2 short:h-8 w-full shrink-0 items-center gap-2.5 rounded-[11px] pr-2 pl-2.5 text-left text-[14.5px] text-text-2 outline-none transition-[background-color,color] duration-150 hover-fine:bg-well-focus hover-fine:text-text focus-visible:outline-solid rail-collapsed:size-10 rail-collapsed:justify-center rail-collapsed:px-0 pointer-coarse:h-11 pointer-coarse:text-lede"
      >
        <IconSearch size={17} className="shrink-0" />
        <span className="flex-1 rail-collapsed:sr-only">
          {t("shell.search")}
        </span>
        <Kbd shortcut="palette" className="rail-collapsed:hidden" />
      </button>

      {/* Only the project tree shrinks and scrolls, down to about six
          projects. The whole list scrolls (and fades) only if even that is
          not enough. */}
      <div
        ref={list.ref}
        data-more={(!inDrawer && list.below) || undefined}
        className={cx(
          "-mx-3 flex flex-col px-3 [--fade:32px] data-more:fade-bottom rail-collapsed:-mx-2 rail-collapsed:items-center rail-collapsed:px-2",
          !inDrawer && "no-scrollbar min-h-0 flex-1 overflow-y-auto",
        )}
      >
        {navGroups.map((group, index) => (
          <section
            key={group.label ?? group.items[0]?.to}
            aria-label={group.label && t(group.label)}
            className={cx(
              "flex flex-col",
              group.items.some((item) => item.tree)
                ? "min-h-[min(150px,100%)] shrink rail-collapsed:min-h-0"
                : "shrink-0",
              index > 0 &&
                "mt-4 short:mt-1.5 short:border-t short:border-line short:pt-1.5 rail-collapsed:mt-3 rail-collapsed:border-t rail-collapsed:border-line rail-collapsed:pt-3",
            )}
          >
            {group.label && (
              <h2 className="mx-2.5 mb-1 shrink-0 text-eyebrow font-medium text-text-3 short:sr-only rail-collapsed:sr-only">
                {t(group.label)}
              </h2>
            )}
            <ul className="flex min-h-0 flex-col rail-collapsed:items-center">
              {group.items
                .filter((item) => visible(item.to))
                .map((item) => (
                  <li
                    key={item.to}
                    className={cx(
                      "relative",
                      item.tree ? "flex min-h-0 flex-col" : "shrink-0",
                    )}
                  >
                    <NavLink
                      item={item}
                      count={item.to === "/inbox" ? inbox : undefined}
                    />
                    {item.tree && <ProjectTree inDrawer={inDrawer} />}
                  </li>
                ))}
            </ul>
          </section>
        ))}
      </div>

      <div className="mt-2 rail-collapsed:hidden">
        <ShellTimer onStart={onTimer} />
      </div>
      {!inDrawer && (
        <div className="mt-2 hidden rail-collapsed:flex rail-collapsed:justify-center">
          <ShellTimer collapsed />
        </div>
      )}
      {!inDrawer && <RailNewTask />}
      <div className={inDrawer ? "mt-3" : "mt-2"}>
        <CurrentUser />
      </div>
    </nav>
  );
}
