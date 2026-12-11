import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { type CSSProperties, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText } from "../lib/api";
import { useFocusBack, useInlineDraft } from "../lib/draft";
import { inputLimit } from "../lib/limits";
import { useAreaOn } from "../shell/areas";
import { useActors, useMe } from "../shell/data";
import { PageHeader } from "../shell/PageHeader";
import { tierHintKey } from "../shell/terms";
import { areaViews, type ProjectView } from "../shell/views";
import { sideKey, tierKey } from "../tasks/labels";
import type { Project } from "../tasks/model";
import { Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { cx } from "../ui/cx";
import { FieldMessage, Textarea } from "../ui/Input";
import { IconCheck, IconChevron, IconClock, IconPencil } from "../ui/icons";
import { Menu, type MenuEntry } from "../ui/Menu";
import type { PageTab } from "../ui/PageTabs";
import { Tooltip } from "../ui/Tooltip";
import { ViewSwitcher } from "../ui/ViewSwitcher";
import { docsQuery } from "../wiki/actions";
import { useProjectActions } from "./data";
import { ProjectTimeDialog } from "./ProjectGlance";
import { ProjectSettings } from "./ProjectSettings";
import { fade } from "./Stand";
import { ago, freshness } from "./time";

/**
 * "Stand": the short, current state every agent reads before working, as one
 * quiet strip on the project page: the text (two lines at most), who wrote
 * it and how old it is. Click it to write; Enter saves, Shift+Enter starts a
 * new line, Esc leaves it as it was. Old text fades and says how old it is.
 */
export function StandCard({
  project,
  hue,
}: {
  project: Project;
  hue?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const actions = useProjectActions();
  const actors = useActors();
  const me = useMe();
  const stand = useInlineDraft({
    save: (text) => actions.setStatus(project, text, me.id),
    describe: (failure) =>
      t("webProjects.retryError", { error: errorText(failure, language) }),
  });
  const author = project.statusBy
    ? actors.byId.get(project.statusBy)
    : undefined;
  const state = project.statusAt ? freshness(project.statusAt) : null;
  const editing = stand.draft !== null;
  const trigger = useRef<HTMLButtonElement>(null);
  useFocusBack(editing, trigger);

  return (
    <section
      aria-label={t("webProjects.statusLabel")}
      style={{ "--h": hue } as CSSProperties}
      className="glass-tile relative overflow-hidden rounded-[16px]"
    >
      <span
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 bg-[radial-gradient(60%_160%_at_0%_0%,color-mix(in_oklab,var(--h)_20%,transparent),transparent_70%)]"
      />
      {editing ? (
        <div className="relative p-2.5">
          <Textarea
            autoFocus
            value={stand.draft ?? ""}
            maxLength={inputLimit("status", me.kind)}
            aria-label={t("webProjects.statusAria")}
            aria-invalid={stand.error ? true : undefined}
            aria-busy={stand.saving || undefined}
            placeholder={t("webProjects.statusPlaceholderLong")}
            onChange={(event) => stand.change(event.target.value)}
            onFocus={(event) =>
              event.currentTarget.setSelectionRange(
                event.currentTarget.value.length,
                event.currentTarget.value.length,
              )
            }
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                stand.submit();
              }
              if (event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                stand.cancel();
              }
            }}
            onBlur={stand.submit}
            className="min-h-[44px] text-body"
          />
          <FieldMessage>{stand.error}</FieldMessage>
        </div>
      ) : (
        <button
          ref={trigger}
          type="button"
          onClick={() => stand.open(project.statusText ?? "")}
          data-own-enter
          title={t("webProjects.writeStatus")}
          className="press relative flex min-h-12 w-full items-start gap-3 rounded-[16px] px-4 py-3 text-left outline-none focus-visible:outline-solid pointer-coarse:min-h-14"
        >
          {project.statusText && project.statusAt && state ? (
            <>
              <span
                className={cx(
                  "line-clamp-2 min-w-0 flex-1 text-body whitespace-pre-line",
                  state === "fresh" ? "text-text" : fade[state],
                )}
              >
                {project.statusText}
              </span>
              <span className="mt-0.5 flex shrink-0 items-center gap-1.5 text-meta text-text-3">
                {author && (
                  <Avatar actor={author} size="xs" me={author.id === me.id} />
                )}
                <time dateTime={project.statusAt} suppressHydrationWarning>
                  {ago(project.statusAt, undefined, language)}
                  {state === "stale" && t("webProjects.staleSuffix")}
                </time>
              </span>
            </>
          ) : (
            <span className="text-body text-text-3">
              {t("webProjects.writeStatusEllipsis")}
            </span>
          )}
        </button>
      )}
    </section>
  );
}

/**
 * The project page's header: the same PageHeader as every destination, so
 * the title never moves. The path and the open count sit in the meta line;
 * focus and settings at the top right.
 */
export function ProjectHeader({
  project,
  parent,
  open,
  hue,
  views,
}: {
  project: Project;
  parent?: Project;
  open: number;
  /** The project's bead hue. */
  hue?: string;
  /** The page's views: tabs, the open one, and how to change it. */
  views: {
    describe: (view: ProjectView) => Omit<PageTab<ProjectView>, "id">;
    value: ProjectView;
    onChange: (view: ProjectView) => void;
  };
}) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const [timing, setTiming] = useState(false);
  const actions = useProjectActions();
  // Everything that is not tasks or timeline sits in one menu at the end of
  // the tabs: the graph, the focus of a product, the settings.
  const menu: MenuEntry[] = [
    ...(project.tier === "produkt"
      ? (["sales", "produkt"] as const).map((side) => ({
          label: t("webProjects.focusOn", { side: t(sideKey[side]) }),
          icon: project.focus === side ? <IconCheck size={14} /> : undefined,
          onSelect: () =>
            void actions.setFocus(
              project,
              project.focus === side ? null : side,
            ),
        }))
      : []),
    ...(project.tier === "produkt" ? (["separator"] as const) : []),
    {
      label: t("webProjects.edit"),
      icon: <IconPencil size={14} />,
      onSelect: () => setEditing(true),
    },
    {
      label: t("webProjects.timeAndBilling"),
      icon: <IconClock size={14} />,
      onSelect: () => setTiming(true),
    },
  ];
  return (
    <>
      <PageHeader
        title={project.name}
        meta={
          <span
            data-own-enter
            className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1"
          >
            <Bead hue={hue} size={10} className="mr-1" />
            <Tooltip content={t(tierHintKey[project.tier])}>
              <Link
                to="/projekte"
                className="rounded-[4px] outline-none hover-fine:text-text focus-visible:outline-solid"
              >
                {t(tierKey[project.tier])}
              </Link>
            </Tooltip>
            {parent && (
              <>
                <IconChevron size={12} className="text-text-3" />
                <Link
                  to="/projekte/$slug"
                  params={{ slug: parent.slug }}
                  className="truncate rounded-[4px] outline-none hover-fine:text-text focus-visible:outline-solid"
                >
                  {parent.name}
                </Link>
              </>
            )}
            <span className="px-1 text-text-3">·</span>
            <span className="tabular">
              {open === 0
                ? t("webProjects.noneOpen")
                : t("webProjects.openCount", { count: open })}
            </span>
            <ProjectDocs project={project} />
          </span>
        }
        tabs={
          <ViewSwitcher
            label={t("webUi.view")}
            views={areaViews.projekt}
            describe={views.describe}
            value={views.value}
            onChange={views.onChange}
            moreLabel={null}
            extraItems={menu}
          />
        }
      />
      <ProjectSettings
        project={project}
        open={editing}
        onOpenChange={setEditing}
      />
      <ProjectTimeDialog
        project={project}
        open={timing}
        onOpenChange={setTiming}
      />
    </>
  );
}

/** The project's wiki documents, one click from its page. */
function ProjectDocs({ project }: { project: Project }) {
  const t = useT();
  const navigate = useNavigate();
  const wiki = useAreaOn("wiki");
  const docs = (useQuery({ ...docsQuery, enabled: wiki }).data ?? []).filter(
    (doc) => doc.project === project.slug && !doc.archivedAt,
  );
  if (!wiki || docs.length === 0) return null;
  const link =
    "rounded-[4px] outline-none hover-fine:text-text hover-fine:underline underline-offset-4 focus-visible:outline-solid";
  const [first] = docs;
  return (
    <>
      <span className="px-1 text-text-3">·</span>
      {docs.length === 1 && first ? (
        <Link to="/wiki/$slug" params={{ slug: first.slug }} className={link}>
          {t("webProjects.documentPrefix")} {first.title}
        </Link>
      ) : (
        <Menu
          align="start"
          label={t("webProjects.documentsFor", { name: project.name })}
          trigger={
            <button type="button" className={cx("tabular", link)}>
              {t("webProjects.documentsCount", { count: docs.length })}
            </button>
          }
          items={docs.map((doc) => ({
            label: doc.title,
            onSelect: () =>
              void navigate({ to: "/wiki/$slug", params: { slug: doc.slug } }),
          }))}
        />
      )}
    </>
  );
}
