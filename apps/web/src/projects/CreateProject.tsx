import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { useEffect, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { ApiError, errorText } from "../lib/api";
import { useInstanceTickets } from "../lib/draft";
import { shellQueries, useProjects } from "../shell/data";
import { tierHintKey } from "../shell/terms";
import { tierKey } from "../tasks/labels";
import { type Project, type Tier, tiers } from "../tasks/model";
import { Button } from "../ui/Button";
import { FieldMessage } from "../ui/Input";
import { Kbd } from "../ui/Kbd";
import {
  archivedProjectsQuery,
  existingProject,
  useProjectActions,
} from "./data";

/**
 * What to do when the name is already a project: restore it from the
 * archive (back into its own area) or open it. Never an error sentence.
 */
function Existing({
  project,
  onDone,
}: {
  project: Project;
  onDone: () => void;
}) {
  const t = useT();
  const actions = useProjectActions();
  const navigate = useNavigate();
  return (
    <div
      role="status"
      className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-2 px-1 text-meta text-text-2"
    >
      <span className="min-w-0 flex-1">
        {project.archivedAt
          ? t("webProjects.existsArchived", {
              name: project.name,
              tier: t(tierKey[project.tier]),
            })
          : t("webProjects.existsActive", {
              name: project.name,
              tier: t(tierKey[project.tier]),
            })}
      </span>
      {project.archivedAt ? (
        <Button
          size="sm"
          onClick={() => {
            onDone();
            void actions.restore(project).catch(() => {});
          }}
        >
          {t("webViews.restore")}
        </Button>
      ) : (
        <Button
          size="sm"
          onClick={() => {
            onDone();
            void navigate({
              to: "/projekte/$slug",
              params: { slug: project.slug },
            });
          }}
        >
          {t("webKeyboard.open")}
        </Button>
      )}
    </div>
  );
}

/**
 * Creates a project inline: name first, the tier comes from the section and
 * the parent from the row it was opened under. Enter creates, Esc closes.
 */
export function CreateProject({
  tier,
  onTierChange,
  parent,
  open,
  onOpenChange,
  onCreated,
}: {
  tier: Tier;
  onTierChange?: (tier: Tier) => void;
  parent?: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (slug: string) => void;
}) {
  const t = useT();
  const language = useLanguage();
  const actions = useProjectActions();
  const active = useProjects().list;
  const archived = useQuery(archivedProjectsQuery);
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [existing, setExisting] = useState<Project | null>(null);
  // An answer only counts for the form that sent the request: not after it
  // was closed (the person may have a newer form open by then).
  const ticket = useInstanceTickets(open);
  useEffect(() => {
    if (open) return;
    setPending(false);
    setName("");
    setError(null);
    setExisting(null);
  }, [open]);

  const label = parent
    ? t("webProjects.subprojectOf", { name: parent.name })
    : t("webProjects.projectIn", { tier: t(tierKey[tier]) });

  if (!open) return null;

  const close = () => {
    setName("");
    setError(null);
    setExisting(null);
    onOpenChange(false);
  };
  const submit = () => {
    const value = name.trim();
    if (!value) return close();
    setError(null);
    const place = parent?.id ?? null;
    const known = existingProject(
      value,
      [...active, ...(archived.data ?? [])],
      place,
    );
    if (known) return setExisting(known);
    setExisting(null);
    // The line stays (disabled) until the server answers, so a failure keeps
    // the name, the message and the way forward.
    setPending(true);
    const current = ticket();
    actions.create({ name: value, tier, parent }).then(
      (project) => {
        // The project exists either way; only a form still on screen is
        // closed, and only then does the page follow it.
        if (!current()) return;
        setPending(false);
        close();
        onCreated(project.slug);
      },
      async (failure) => {
        if (!current()) return;
        setPending(false);
        // Someone else may have just created or archived it: fetch both
        // lists again and look in what came back, not in the old ones.
        if (failure instanceof ApiError && failure.code === "conflict") {
          const [fresh, gone] = await Promise.all([
            client
              .refetchQueries({ queryKey: shellQueries.projects.queryKey })
              .then(() =>
                client.getQueryData<Project[]>(shellQueries.projects.queryKey),
              ),
            archived.refetch(),
          ]);
          if (!current()) return;
          const found = existingProject(
            value,
            [...(fresh ?? []), ...(gone.data ?? [])],
            place,
          );
          if (found) return setExisting(found);
        }
        setError(errorText(failure, language));
      },
    );
  };

  return (
    <div className="py-1.5">
      <div className="flex h-11 items-center gap-3 rounded-card border border-line-strong bg-raised px-3.5 focus-within:border-strom focus-within:ring-2 focus-within:ring-strom/25">
        <span
          aria-hidden="true"
          className="size-1.5 shrink-0 rounded-full border border-text-3"
        />
        <input
          // biome-ignore lint/a11y/noAutofocus: opened on purpose to type a name
          autoFocus
          value={name}
          disabled={pending}
          aria-label={label}
          aria-invalid={error ? true : undefined}
          placeholder={
            parent
              ? t("webProjects.subprojectNamePlaceholder")
              : t("webProjects.projectNamePlaceholder")
          }
          maxLength={fieldLimits.projectName}
          onChange={(event) => {
            setName(event.target.value);
            setError(null);
            setExisting(null);
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              submit();
            }
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              close();
              // Back to the button that opened it, once the input is gone.
              if (parent)
                requestAnimationFrame(() =>
                  document
                    .querySelector<HTMLAnchorElement>(
                      `[data-project="${parent.slug}"] a`,
                    )
                    ?.focus(),
                );
            }
          }}
          className="min-w-0 flex-1 bg-transparent text-body text-text outline-none placeholder:text-text-3"
        />
        {onTierChange && (
          <select
            className="select-capsule"
            aria-label={t("webProjects.category")}
            value={tier}
            onChange={(event) => {
              const next = tiers.find((value) => value === event.target.value);
              if (next) onTierChange(next);
            }}
            disabled={pending}
          >
            {tiers.map((value) => (
              <option key={value} value={value}>
                {t(tierKey[value])}
              </option>
            ))}
          </select>
        )}
        <Kbd keys={["Enter"]} className="pointer-coarse:hidden" />
      </div>
      {/* Pointer and touch need buttons too, not only Enter and Esc. */}
      <div className="mt-1.5 flex items-center justify-end gap-1.5">
        {onTierChange && !error && !existing && (
          <p className="mr-auto min-w-0 truncate px-1 text-meta text-text-3 max-sm:hidden">
            {t(tierHintKey[tier])}
          </p>
        )}
        <Button
          size="sm"
          variant="ghost"
          disabled={pending}
          onPointerDown={(event) => event.preventDefault()}
          onClick={close}
        >
          {t("webUi.cancel")}
        </Button>
        <Button
          size="sm"
          disabled={pending || !name.trim()}
          onPointerDown={(event) => event.preventDefault()}
          onClick={submit}
        >
          {t("capture.create")}
        </Button>
      </div>
      <FieldMessage>{error}</FieldMessage>
      {existing && <Existing project={existing} onDone={close} />}
    </div>
  );
}
