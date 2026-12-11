import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { useProjects } from "../shell/data";
import { timeAgo } from "../tasks/model";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { EmptyState } from "../ui/EmptyState";
import { toast } from "../ui/Toast";
import { MemoryPeriods } from "./MemoryPeriods";
import { parseTime } from "./model";

export function MemoryArchive() {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  const { hue } = useProjects();
  const [busy, setBusy] = useState<string | null>(null);

  const projectsQuery = useQuery(
    opQuery("project.list", { dormant: true, archived: true }),
  );
  const docsQuery = useQuery(
    opQuery("doc.list", { archived: true, limit: 200 }),
  );

  const dormantProjects = (projectsQuery.data ?? []).filter(
    (p) => p.dormantAt && !p.archivedAt,
  );
  const archivedProjects = (projectsQuery.data ?? []).filter(
    (p) => p.archivedAt,
  );
  const fadedOrStaleDocs = (docsQuery.data ?? []).filter(
    (d) => !d.archivedAt && (d.faded || d.stale || d.draft),
  );

  const refresh = () => {
    void client.invalidateQueries({ queryKey: opKey("project.list") });
    void client.invalidateQueries({ queryKey: opKey("doc.list") });
    void client.invalidateQueries({ queryKey: opKey("inbox.list") });
  };

  const run = async (key: string, fn: () => Promise<unknown>, msg: string) => {
    setBusy(key);
    try {
      await fn();
      toast(msg);
      refresh();
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setBusy(null);
    }
  };

  if (
    !projectsQuery.isLoading &&
    !docsQuery.isLoading &&
    dormantProjects.length === 0 &&
    archivedProjects.length === 0 &&
    fadedOrStaleDocs.length === 0
  ) {
    return <EmptyState>{t("webWiki.geradeRuhtNichtsUnd")}</EmptyState>;
  }

  return (
    <div className="flex flex-col gap-8">
      {/* Dormant projects */}
      <section aria-labelledby="dormant-projects">
        <div className="flex flex-col gap-0.5 pb-2.5 sm:flex-row sm:items-baseline sm:justify-between sm:gap-2">
          <h2
            id="dormant-projects"
            className="text-eyebrow font-semibold text-text-2"
          >
            {t("webWiki.ruhendeProjekte", { length: dormantProjects.length })}
          </h2>
          <span className="text-[12.5px] text-text-3">
            {t("webWiki.automatischStillNachInaktivitaet")}
          </span>
        </div>

        {dormantProjects.length === 0 ? (
          <p className="text-meta text-text-3">
            {t("webWiki.keineRuhendenProjekte")}
          </p>
        ) : (
          <ul className="space-y-2.5">
            {dormantProjects.map((project) => (
              <li
                key={project.id}
                className="glass-tile flex flex-col gap-2.5 rounded-[16px] border border-line px-4 py-3 sm:flex-row sm:items-center sm:gap-3"
              >
                <div className="flex min-w-0 flex-1 items-center gap-3">
                  <Bead hue={hue(project.slug)} />
                  <div className="min-w-0 flex-1">
                    <Link
                      to="/projekte/$slug"
                      params={{ slug: project.slug }}
                      className="block truncate text-title font-semibold text-text hover-fine:underline"
                    >
                      {project.name}
                    </Link>
                    <p className="text-meta text-text-2">
                      {t("webWiki.ruhendSeit")}{" "}
                      {project.dormantAt
                        ? timeAgo(project.dormantAt, undefined, language)
                        : t("webWiki.einigerZeit")}
                      {project.statusText ? ` · ${project.statusText}` : ""}
                    </p>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <Chip>{t("webWiki.ruhend")}</Chip>
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={busy !== null}
                    onClick={() =>
                      void run(
                        `wake:${project.slug}`,
                        () => op("project.restore", { slug: project.slug }),
                        t("webWiki.projectWoken", { name: project.name }),
                      )
                    }
                  >
                    {t("webWiki.aufwecken")}
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      {/* Faded, stale and draft wiki pages; archived ones are in the tree's Archiv. */}
      <section aria-labelledby="faded-docs">
        <div className="flex flex-col gap-0.5 pb-2.5 sm:flex-row sm:items-baseline sm:justify-between sm:gap-2">
          <h2
            id="faded-docs"
            className="text-eyebrow font-semibold text-text-2"
          >
            {t("webWiki.verblassteVeralteteEntwurfsseiten", {
              length: fadedOrStaleDocs.length,
            })}
          </h2>
          <span className="text-[12.5px] text-text-3">
            {t("webWiki.nichtsWirdGeloeschtBleibt")}
          </span>
        </div>

        {fadedOrStaleDocs.length === 0 ? (
          <p className="text-meta text-text-3">
            {t("webWiki.alleWikiSeitenSind")}
          </p>
        ) : (
          <ul className="space-y-2.5">
            {fadedOrStaleDocs.map((doc) => (
              <li
                key={doc.id}
                className="glass-tile flex flex-col gap-2.5 rounded-[16px] border border-line px-4 py-3 sm:flex-row sm:items-center sm:gap-3"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <Link
                      to="/wiki/$slug"
                      params={{ slug: doc.slug }}
                      className="truncate text-title font-semibold text-text hover-fine:underline"
                    >
                      {doc.title}
                    </Link>
                    {doc.draft && (
                      <Chip tone="draft">{t("labels.statusDraft")}</Chip>
                    )}
                    {doc.faded && (
                      <Chip tone="warn">{t("webWiki.ausgeblendet")}</Chip>
                    )}
                    {!doc.faded && doc.stale && (
                      <Chip tone="warn">{t("webWiki.pruefen")}</Chip>
                    )}
                  </div>
                  <p className="mt-0.5 text-meta text-text-2">
                    {t("webWiki.zuletztGeaendert", {
                      value: doc.project ?? t("webWiki.allgemein"),
                    })}{" "}
                    {timeAgo(
                      new Date(parseTime(doc.updatedAt)).toISOString(),
                      undefined,
                      language,
                    )}
                  </p>
                </div>

                <div className="flex shrink-0 flex-wrap gap-1.5">
                  {doc.draft ? (
                    <>
                      <Button
                        size="sm"
                        variant="primary"
                        disabled={busy !== null}
                        onClick={() =>
                          void run(
                            `approve:${doc.slug}`,
                            () => op("doc.verify", { slug: doc.slug }),
                            t("webWiki.pageApproved"),
                          )
                        }
                      >
                        {t("webWiki.freigeben")}
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={busy !== null}
                        onClick={() =>
                          void run(
                            `reject:${doc.slug}`,
                            () => op("doc.archive", { slug: doc.slug }),
                            t("webWiki.draftDiscarded"),
                          )
                        }
                      >
                        {t("webWiki.verwerfen")}
                      </Button>
                    </>
                  ) : (
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy !== null}
                      onClick={() =>
                        void run(
                          `verify:${doc.slug}`,
                          () => op("doc.verify", { slug: doc.slug }),
                          doc.faded
                            ? t("webWiki.pageShown")
                            : t("webWiki.summaryConfirmed"),
                        )
                      }
                    >
                      {doc.faded
                        ? t("webWiki.wiederEinblenden")
                        : t("webWiki.stimmtNoch")}
                    </Button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      {archivedProjects.length > 0 && (
        <section aria-labelledby="archived-projects">
          <h2
            id="archived-projects"
            className="pb-2.5 text-eyebrow font-semibold text-text-2"
          >
            {t("webWiki.archivierteProjekte", {
              length: archivedProjects.length,
            })}
          </h2>
          <ul className="space-y-2">
            {archivedProjects.map((project) => (
              <li
                key={project.id}
                className="flex flex-wrap items-center gap-3 rounded-[14px] border border-line bg-fill-1 px-4 py-2.5"
              >
                <Bead hue={hue(project.slug)} />
                <Link
                  to="/projekte/$slug"
                  params={{ slug: project.slug }}
                  className="min-w-0 flex-1 truncate text-meta font-medium text-text hover-fine:underline"
                >
                  {project.name}
                </Link>
                <Chip>{t("webWiki.archiviert2")}</Chip>
              </li>
            ))}
          </ul>
        </section>
      )}
      <MemoryPeriods />
    </div>
  );
}
