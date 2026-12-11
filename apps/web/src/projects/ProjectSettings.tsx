import { useNavigate } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { useId, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { errorText } from "../lib/api";
import { useProjects } from "../shell/data";
import { tierHintKey } from "../shell/terms";
import { tierKey } from "../tasks/labels";
import { type Project, type Tier, tiers } from "../tasks/model";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { projectColors } from "../ui/hue";
import { FieldMessage, Input } from "../ui/Input";
import { IconArchive, IconCheck } from "../ui/icons";
import { useProjectActions } from "./data";

const colorKeys: Record<string, PlainKey> = {
  "#a78bfa": "webProjects.colorViolet",
  "#5fd4f5": "webProjects.colorCyan",
  "#ff8fb1": "webProjects.colorRose",
  "#c8e870": "webProjects.colorLime",
  "#8fa8ff": "webProjects.colorPeriwinkle",
  "#62e6b4": "webProjects.colorMint",
  "#f0d9a8": "webProjects.colorSand",
  "#e58cf0": "webProjects.colorOrchid",
  "#dfe6f5": "webProjects.colorSilver",
};

/**
 * Everything about a project in one place: name, area (with what each area
 * means), colour, and archiving. Opened from the project page and the row
 * menu on Projekte.
 */
export function ProjectSettings({
  project,
  open,
  onOpenChange,
}: {
  project: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={t("webProjects.editTitle", { name: project.name })}
      className="w-[min(560px,calc(100vw-32px))]"
    >
      {open && (
        <SettingsForm
          key={project.id}
          project={project}
          onDone={() => onOpenChange(false)}
        />
      )}
    </Dialog>
  );
}

function SettingsForm({
  project,
  onDone,
}: {
  project: Project;
  onDone: () => void;
}) {
  const t = useT();
  const language = useLanguage();
  const actions = useProjectActions();
  const navigate = useNavigate();
  const { hue, list } = useProjects();
  // Only what was changed here; everything else reads through to the project.
  const [edits, setEdits] = useState<
    Partial<Pick<Project, "name" | "tier" | "color">>
  >({});
  const name = edits.name ?? project.name;
  const tier = edits.tier ?? project.tier;
  const color = edits.color !== undefined ? edits.color : project.color;
  const setName = (value: string) => setEdits((e) => ({ ...e, name: value }));
  const setTier = (value: Tier) => setEdits((e) => ({ ...e, tier: value }));
  const setColor = (value: string | null) =>
    setEdits((e) => ({ ...e, color: value }));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const nameId = useId();
  const shown = color ?? hue(project.slug) ?? null;
  const taken = new Set(
    list
      .filter((p) => p.id !== project.id && !p.parentId)
      .map((p) => (p.color ?? hue(p.slug))?.toLowerCase()),
  );
  const child = !!project.parentId;

  const save = async () => {
    const trimmed = name.trim();
    if (!trimmed) return setError(t("webProjects.nameRequired"));
    setBusy(true);
    setError(null);
    try {
      await actions.update(project, {
        name: trimmed,
        tier,
        color,
        ...(tier !== "produkt" && project.focus ? { focus: null } : {}),
      });
      onDone();
    } catch (failure) {
      setError(errorText(failure, language));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="flex flex-col gap-5 px-6 pt-4 pb-6"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <div className="flex flex-col gap-1.5">
        <label htmlFor={nameId} className="text-meta font-medium text-text-2">
          {t("webProjects.nameLabel")}
        </label>
        <Input
          id={nameId}
          value={name}
          maxLength={fieldLimits.projectName}
          aria-invalid={error ? true : undefined}
          onChange={(event) => {
            setName(event.target.value);
            setError(null);
          }}
        />
        <FieldMessage>{error}</FieldMessage>
      </div>

      <fieldset className="flex flex-col gap-1.5" disabled={child}>
        <legend className="mb-1.5 text-meta font-medium text-text-2">
          {t("webProjects.areaLabel")}
          {child && (
            <span className="font-normal text-text-3">
              {" "}
              {t("webProjects.sameAsParent")}
            </span>
          )}
        </legend>
        {tiers.map((value) => (
          <label
            key={value}
            className={cx(
              "flex cursor-pointer items-start gap-3 rounded-[14px] px-3.5 py-2.5 transition-[background-color] duration-150 has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-strom has-[:disabled]:cursor-default has-[:disabled]:opacity-60",
              tier === value ? "glass-lit" : "hover-fine:bg-fill-1",
            )}
          >
            <input
              type="radio"
              name="tier"
              value={value}
              checked={tier === value}
              onChange={() => setTier(value)}
              className="sr-only"
            />
            <span
              aria-hidden="true"
              className={cx(
                "mt-[3px] grid size-4 shrink-0 place-items-center rounded-full border",
                tier === value
                  ? "border-strom bg-strom text-ink"
                  : "border-line-strong",
              )}
            >
              {tier === value && <IconCheck size={10} strokeWidth={2.2} />}
            </span>
            <span className="min-w-0">
              <span className="block text-body font-medium text-text">
                {t(tierKey[value])}
              </span>
              <span className="block text-meta text-text-2">
                {t(tierHintKey[value])}
              </span>
            </span>
          </label>
        ))}
      </fieldset>

      <fieldset>
        <legend className="mb-2 text-meta font-medium text-text-2">
          {t("webProjects.colorLabel")}
          {child && !project.color && (
            <span className="font-normal text-text-3">
              {" "}
              {t("webProjects.shadeOfParent")}
            </span>
          )}
        </legend>
        <div className="flex flex-wrap gap-1.5">
          {projectColors.map((value) => {
            const on = shown?.toLowerCase() === value;
            const colorName = colorKeys[value] ? t(colorKeys[value]) : value;
            return (
              <label
                key={value}
                title={
                  !on && taken.has(value)
                    ? t("webProjects.colorTaken", { color: colorName })
                    : colorName
                }
                className={cx(
                  "relative grid size-11 cursor-pointer place-items-center rounded-full transition-[background-color] duration-150 has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-strom",
                  on ? "glass-lit" : "hover-fine:bg-fill-2",
                )}
              >
                <input
                  type="radio"
                  name="color"
                  value={value}
                  checked={on}
                  onChange={() => setColor(value)}
                  className="sr-only"
                  aria-label={colorName}
                />
                <Bead hue={value} size={14} />
                {!on && taken.has(value) && (
                  <span
                    aria-hidden="true"
                    className="absolute right-2 bottom-2 size-1.5 rounded-full bg-text-3"
                  />
                )}
              </label>
            );
          })}
        </div>
        <p className="mt-1.5 text-meta text-text-3">
          {t("webProjects.colorTakenHint")}
        </p>
      </fieldset>

      <div className="flex flex-wrap items-center gap-2 pt-1 max-sm:flex-row max-sm:justify-end">
        <Button
          variant="ghost"
          icon={<IconArchive size={14} />}
          className="max-sm:order-last max-sm:mr-auto max-sm:-ml-3"
          onClick={() => {
            onDone();
            void actions.archive(project);
            void navigate({ to: "/projekte" });
          }}
        >
          {t("webProjects.archiveAction")}
        </Button>
        <span className="flex-1 max-sm:hidden" />
        <Button variant="ghost" onClick={onDone} className="max-sm:ml-auto">
          {t("webUi.cancel")}
        </Button>
        <Button type="submit" variant="primary" disabled={busy}>
          {t("webTasks.save")}
        </Button>
      </div>
    </form>
  );
}
