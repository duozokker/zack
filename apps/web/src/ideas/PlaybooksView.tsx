import { t as message } from "@zack/i18n";
import { useState } from "react";
import { useLanguage, useT } from "../i18n";
import { inputLimit } from "../lib/limits";
import { useMe, useWorkspaceLanguage } from "../shell/data";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { EmptyState } from "../ui/EmptyState";
import { Fold } from "../ui/Fold";
import { Input, Textarea } from "../ui/Input";
import {
  IconCopy,
  IconMore,
  IconPencil,
  IconPlus,
  IconTrash,
} from "../ui/icons";
import { Menu } from "../ui/Menu";
import { type PlaybookItem, playbookAssigneeLabel } from "./model";
import { useIdeaMutations } from "./queries";

type StepDraft = PlaybookItem["steps"][number];

import { localizePlaybook } from "./built-in-copy";

export function PlaybooksView({ playbooks }: { playbooks: PlaybookItem[] }) {
  const language = useLanguage();
  const workspaceLanguage = useWorkspaceLanguage();
  const t = useT();
  const [editing, setEditing] = useState<PlaybookItem | "new" | null>(null);
  const { run } = useIdeaMutations();

  async function copyPlaybook(pb: PlaybookItem) {
    const suffix = Math.floor(100 + Math.random() * 900);
    const newSlug = `${pb.slug}-kopie-${suffix}`.slice(0, 75);
    const created = await run(
      "playbook.copy",
      {
        slug: pb.slug,
        newSlug,
        name: message(workspaceLanguage, "serverPlaybooks.copyName", {
          name: localizePlaybook(pb, workspaceLanguage).name,
        }),
      },
      t("webIdeas.vorlageKopiert", {
        name: localizePlaybook(pb, language).name,
      }),
    );
    if (created) setEditing(created);
  }

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="max-w-[620px] text-meta text-text-2">
          {t("webIdeas.wiederverwendbareRezepteFuerValidierungsexperimente")}
        </p>
        <Button
          variant="primary"
          size="sm"
          icon={<IconPlus size={14} />}
          onClick={() => setEditing("new")}
        >
          {t("webIdeas.neueVorlage")}
        </Button>
      </div>

      {playbooks.length === 0 ? (
        <EmptyState
          action={
            <Button variant="primary" onClick={() => setEditing("new")}>
              {t("webIdeas.ersteVorlageAnlegen")}
            </Button>
          }
        >
          {t("webIdeas.hierLiegenEureWiederverwendbaren")}
        </EmptyState>
      ) : (
        <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
          {playbooks.map((original) => {
            const pb = localizePlaybook(original, language);
            return (
              <article
                key={pb.id}
                id={`playbook-${pb.slug}`}
                className="glass-tile flex flex-col gap-2 rounded-[18px] p-4 sm:p-5"
              >
                <div className="flex items-start gap-3">
                  <div className="min-w-0 flex-1">
                    <h3 className="text-title font-semibold text-text">
                      {pb.name}
                    </h3>
                    <p className="mt-0.5 text-meta text-text-3">
                      {pb.durationLabel}
                      {!pb.builtIn && t("webIdeas.eigeneVorlage")}
                    </p>
                  </div>
                  <Menu
                    label={t("webIdeas.aktionenFuer", { name: pb.name })}
                    trigger={
                      <Button
                        variant="ghost"
                        size="sm"
                        square
                        aria-label={t("webIdeas.aktionenFuer", {
                          name: pb.name,
                        })}
                        icon={<IconMore size={14} />}
                        className="-mt-1 -mr-2"
                      />
                    }
                    items={[
                      {
                        label: t("webIdeas.kopieren"),
                        icon: <IconCopy size={14} />,
                        onSelect: () => void copyPlaybook(original),
                      },
                      {
                        label: t("webIdeas.bearbeiten"),
                        icon: <IconPencil size={14} />,
                        onSelect: () =>
                          setEditing(
                            localizePlaybook(original, workspaceLanguage),
                          ),
                      },
                    ]}
                  />
                </div>

                <p className="text-meta text-text-2">{pb.whenToUse}</p>

                <Fold
                  className="mt-auto pt-1"
                  summary={t("webIdeas.schritte2", { length: pb.steps.length })}
                >
                  <div className="flex flex-col gap-3 pt-1">
                    <ol className="flex flex-col gap-1.5 text-meta">
                      {pb.steps.map((step) => (
                        <li
                          key={`${step.dayOffset}-${step.title}`}
                          className="flex items-baseline gap-2"
                        >
                          <span className="w-8 shrink-0 font-mono text-[11.5px] text-text-3">
                            {t("webIdeas.stepOffset", { days: step.dayOffset })}
                          </span>
                          <span className="min-w-0 flex-1 break-words text-text">
                            {step.title}
                          </span>
                          <span className="shrink-0 text-[11.5px] text-text-3">
                            {t(playbookAssigneeLabel[step.defaultAssignee])}
                          </span>
                        </li>
                      ))}
                    </ol>
                    <div className="rounded-card bg-fill-1 px-3 py-2.5 text-meta">
                      <p className="text-text">
                        <span className="text-text-3">
                          {t("webIdeas.hypothese")}{" "}
                        </span>
                        {pb.hypothesisTemplate}
                      </p>
                      <p className="mt-1 text-text-2">
                        <span className="text-text-3">
                          {t("webIdeas.schwelle")}{" "}
                        </span>
                        {pb.defaultThreshold}
                      </p>
                    </div>
                    {pb.notice && (
                      <p className="rounded-card bg-bernstein/10 px-3 py-2 text-[12.5px] text-text-2 shadow-[inset_0_0_0_1px_rgb(255_196_90/0.28)]">
                        {pb.notice}
                      </p>
                    )}
                  </div>
                </Fold>
              </article>
            );
          })}
        </div>
      )}

      <Dialog
        open={editing !== null}
        onOpenChange={(open) => {
          if (!open) setEditing(null);
        }}
        title={
          editing === "new"
            ? t("webIdeas.neueVorlageAnlegen")
            : t("webIdeas.vorlageBearbeiten", {
                value: editing?.name ?? "",
              })
        }
        className="sm:w-[min(680px,calc(100vw-32px))]"
      >
        {editing && (
          <PlaybookEditor
            initial={editing === "new" ? null : editing}
            close={() => setEditing(null)}
          />
        )}
      </Dialog>
    </div>
  );
}

function PlaybookEditor({
  initial,
  close,
}: {
  initial: PlaybookItem | null;
  close: () => void;
}) {
  const t = useT();
  const me = useMe();
  const workspaceLanguage = useWorkspaceLanguage();
  const [name, setName] = useState(initial?.name ?? "");
  const [slug, setSlug] = useState(initial?.slug ?? "");
  const [whenToUse, setWhenToUse] = useState(initial?.whenToUse ?? "");
  const [hypothesisTemplate, setHypothesisTemplate] = useState(
    initial?.hypothesisTemplate ??
      message(workspaceLanguage, "webIdeas.mindestensXVonY"),
  );
  const [metric, setMetric] = useState(initial?.metric ?? "");
  const [defaultThreshold, setDefaultThreshold] = useState(
    initial?.defaultThreshold ?? "",
  );
  const [typicalDurationDays, setTypicalDurationDays] = useState(
    initial?.typicalDurationDays ?? 7,
  );
  const [durationLabel, setDurationLabel] = useState(
    initial?.durationLabel ??
      message(workspaceLanguage, "webIdeas.defaultTemplateDuration"),
  );
  const [notice, setNotice] = useState(initial?.notice ?? "");
  const [steps, setSteps] = useState<(StepDraft & { _id: string })[]>(() =>
    (
      initial?.steps ?? [
        {
          title: message(workspaceLanguage, "webIdeas.ersterSchritt"),
          body: "",
          weight: "easy" as const,
          defaultAssignee: "agent" as const,
          dayOffset: 0,
        },
      ]
    ).map((step, i) => ({ ...step, _id: `s-${i}-${step.title}` })),
  );
  const [busy, setBusy] = useState(false);
  const { run } = useIdeaMutations();

  const updateStep = (idx: number, patch: Partial<StepDraft>) => {
    setSteps((prev) =>
      prev.map((step, i) => (i === idx ? { ...step, ...patch } : step)),
    );
  };

  async function save(e: React.FormEvent) {
    e.preventDefault();
    if (busy) return;
    const cleanSteps = steps
      .filter((s) => s.title.trim())
      .map((s) => ({
        title: s.title.trim(),
        body: s.body?.trim() || null,
        weight: s.weight,
        defaultAssignee: s.defaultAssignee,
        dayOffset: Math.max(0, Math.min(90, Number(s.dayOffset) || 0)),
      }));
    setBusy(true);
    try {
      if (initial) {
        await run(
          "playbook.update",
          {
            slug: initial.slug,
            name: name.trim(),
            whenToUse: whenToUse.trim(),
            hypothesisTemplate: hypothesisTemplate.trim(),
            metric: metric.trim(),
            defaultThreshold: defaultThreshold.trim(),
            typicalDurationDays,
            durationLabel:
              durationLabel.trim() ||
              message(
                workspaceLanguage,
                "serverPlaybooks.defaultDurationDays",
                {
                  days: typicalDurationDays,
                },
              ),
            steps: cleanSteps,
            notice: notice.trim() || null,
          },
          t("webIdeas.vorlageGespeichert"),
        );
      } else {
        const cleanSlug =
          slug.trim() ||
          name
            .toLowerCase()
            .replace(/ä/g, "ae")
            .replace(/ö/g, "oe")
            .replace(/ü/g, "ue")
            .replace(/ß/g, "ss")
            .replace(/[^a-z0-9]+/g, "-")
            .replace(/^-+|-+$/g, "")
            .slice(0, 60);
        await run(
          "playbook.create",
          {
            slug: cleanSlug,
            name: name.trim(),
            whenToUse: whenToUse.trim(),
            hypothesisTemplate: hypothesisTemplate.trim(),
            metric: metric.trim(),
            defaultThreshold: defaultThreshold.trim(),
            typicalDurationDays,
            durationLabel:
              durationLabel.trim() ||
              message(
                workspaceLanguage,
                "serverPlaybooks.defaultDurationDays",
                {
                  days: typicalDurationDays,
                },
              ),
            steps: cleanSteps,
            notice: notice.trim() || null,
          },
          t("webIdeas.vorlageAngelegt"),
        );
      }
      close();
    } finally {
      setBusy(false);
    }
  }

  async function archive() {
    if (!initial || busy) return;
    setBusy(true);
    try {
      await run(
        "playbook.archive",
        { slug: initial.slug },
        t("webIdeas.vorlageArchiviert", { name: initial.name }),
        true,
      );
      close();
    } finally {
      setBusy(false);
    }
  }

  return (
    <form
      onSubmit={save}
      className="scroll-fade flex max-h-[76dvh] flex-col gap-3.5 overflow-y-auto px-6 pt-4 pb-6"
    >
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="flex flex-col gap-1">
          <label
            htmlFor="pb-name"
            className="text-eyebrow font-medium text-text-3"
          >
            {t("settings.name")}
          </label>
          <Input
            id="pb-name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            required
          />
        </div>
        {!initial ? (
          <div className="flex flex-col gap-1">
            <label
              htmlFor="pb-slug"
              className="text-eyebrow font-medium text-text-3"
            >
              {t("webIdeas.slugFuerCli")}
            </label>
            <Input
              id="pb-slug"
              value={slug}
              onChange={(e) => setSlug(e.target.value)}
              placeholder={t("webIdeas.zBPartnerCheck")}
            />
          </div>
        ) : (
          <div className="flex flex-col gap-1">
            <label
              htmlFor="pb-duration-label"
              className="text-eyebrow font-medium text-text-3"
            >
              {t("webIdeas.dauerAnzeige")}
            </label>
            <Input
              id="pb-duration-label"
              value={durationLabel}
              onChange={(e) => setDurationLabel(e.target.value)}
            />
          </div>
        )}
      </div>

      <div className="flex flex-col gap-1">
        <label
          htmlFor="pb-when"
          className="text-eyebrow font-medium text-text-3"
        >
          {t("webIdeas.wannSinnvoll")}
        </label>
        <Textarea
          id="pb-when"
          value={whenToUse}
          onChange={(e) => setWhenToUse(e.target.value)}
          required
        />
      </div>

      <div className="flex flex-col gap-1">
        <label
          htmlFor="pb-hyp"
          className="text-eyebrow font-medium text-text-3"
        >
          {t("webIdeas.hypothesenVorlage")}
        </label>
        <Textarea
          id="pb-hyp"
          value={hypothesisTemplate}
          onChange={(e) => setHypothesisTemplate(e.target.value)}
          required
        />
      </div>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_1fr_110px]">
        <div className="flex flex-col gap-1">
          <label
            htmlFor="pb-metric"
            className="text-eyebrow font-medium text-text-3"
          >
            {t("webIdeas.messgroesse2")}
          </label>
          <Input
            id="pb-metric"
            value={metric}
            onChange={(e) => setMetric(e.target.value)}
            required
          />
        </div>
        <div className="flex flex-col gap-1">
          <label
            htmlFor="pb-threshold"
            className="text-eyebrow font-medium text-text-3"
          >
            {t("webIdeas.standardSchwelle")}
          </label>
          <Input
            id="pb-threshold"
            value={defaultThreshold}
            onChange={(e) => setDefaultThreshold(e.target.value)}
            required
          />
        </div>
        <div className="flex flex-col gap-1">
          <label
            htmlFor="pb-days"
            className="text-eyebrow font-medium text-text-3"
          >
            {t("webIdeas.tage")}
          </label>
          <Input
            id="pb-days"
            type="number"
            min={1}
            max={180}
            value={typicalDurationDays}
            onChange={(e) =>
              setTypicalDurationDays(Number(e.target.value) || 7)
            }
          />
        </div>
      </div>

      <div className="flex flex-col gap-1">
        <label
          htmlFor="pb-notice"
          className="text-eyebrow font-medium text-text-3"
        >
          {t("webIdeas.hinweisOptionalZB")}
        </label>
        <Textarea
          id="pb-notice"
          value={notice}
          onChange={(e) => setNotice(e.target.value)}
          placeholder={t("webIdeas.optionalerHinweisAufDer")}
        />
      </div>

      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between">
          <span className="text-eyebrow font-medium text-text-3">
            {t("webIdeas.schritte", { length: steps.length })}
          </span>
          <Button
            variant="ghost"
            size="sm"
            icon={<IconPlus size={13} />}
            onClick={() =>
              setSteps((prev) => [
                ...prev,
                {
                  _id: `s-${Date.now()}-${prev.length}`,
                  title: "",
                  body: "",
                  weight: "easy",
                  defaultAssignee: "agent",
                  dayOffset: prev.length,
                },
              ])
            }
          >
            {t("webIdeas.schrittHinzufuegen")}
          </Button>
        </div>
        {steps.map((step, idx) => (
          <div
            key={step._id}
            className="glass-tile grid grid-cols-1 gap-2 rounded-card p-3 sm:grid-cols-[1fr_110px_115px_72px_32px]"
          >
            <Input
              value={step.title}
              maxLength={inputLimit("title", me.kind)}
              onChange={(e) => updateStep(idx, { title: e.target.value })}
              placeholder={t("webIdeas.aufgabentitel")}
              className="h-9 text-meta"
            />
            <select
              aria-label={t("webIdeas.zustaendigkeit")}
              value={step.defaultAssignee}
              onChange={(e) =>
                updateStep(idx, {
                  defaultAssignee: e.target
                    .value as StepDraft["defaultAssignee"],
                })
              }
              className="well select-field h-9 rounded-control px-2.5 text-[12.5px] text-text outline-none"
            >
              <option value="owner">{t("webIdeas.verantwortlich")}</option>
              <option value="agent">{t("labels.weightEasyHint")}</option>
              <option value="nobody">{t("labels.statusTodo")}</option>
            </select>
            <select
              aria-label={t("labels.fieldWeight")}
              value={step.weight}
              onChange={(e) =>
                updateStep(idx, {
                  weight: e.target.value as StepDraft["weight"],
                })
              }
              className="well select-field h-9 rounded-control px-2.5 text-[12.5px] text-text outline-none"
            >
              <option value="easy">{t("webIdeas.leichtAgent")}</option>
              <option value="hard">{t("webIdeas.anspruchsvoll")}</option>
              <option value="big">{t("labels.weightBig")}</option>
            </select>
            <Input
              type="number"
              min={0}
              max={90}
              aria-label={t("webIdeas.tagOffset")}
              value={step.dayOffset}
              onChange={(e) =>
                updateStep(idx, { dayOffset: Number(e.target.value) || 0 })
              }
              className="h-9 text-center font-mono text-[12.5px]"
            />
            <button
              type="button"
              aria-label={t("webIdeas.schrittEntfernen")}
              onClick={() =>
                setSteps((prev) => prev.filter((_, i) => i !== idx))
              }
              className="flex h-9 w-8 items-center justify-center rounded-control text-text-3 hover-fine:bg-fill-2 hover-fine:text-text"
            >
              <IconTrash size={14} />
            </button>
          </div>
        ))}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
        <div>
          {initial && !initial.builtIn && (
            <Button variant="danger" size="sm" onClick={() => void archive()}>
              {t("webIdeas.archivieren")}
            </Button>
          )}
        </div>
        <div className="flex items-center gap-2">
          <Button variant="ghost" onClick={close}>
            {t("webIdeas.abbrechen")}
          </Button>
          <Button type="submit" variant="primary" disabled={busy}>
            {t("settings.save")}
          </Button>
        </div>
      </div>
    </form>
  );
}
