import { Link, useNavigate } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../i18n";
import { inputLimit } from "../lib/limits";
import { useMe } from "../shell/data";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { Dialog } from "../ui/Dialog";
import { Input, Textarea } from "../ui/Input";
import { findSimilarIdeas, ideaId, stageLabel } from "./model";
import { useIdeaMutations, useIdeas } from "./queries";

const listeners = new Set<() => void>();
export function openQuickIdea() {
  for (const listener of listeners) listener();
}

export function QuickIdeaDialog() {
  const t = useT();
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const show = () => setOpen(true);
    listeners.add(show);
    return () => {
      listeners.delete(show);
    };
  }, []);

  return (
    <Dialog
      open={open}
      onOpenChange={setOpen}
      title={t("webIdeas.ideeFesthalten")}
      description={t("webIdeas.titelReichtFuerDen")}
      placement="center"
      className="sm:w-[min(560px,calc(100vw-32px))]"
    >
      {open && <QuickIdeaForm close={() => setOpen(false)} />}
    </Dialog>
  );
}

function QuickIdeaForm({ close }: { close: () => void }) {
  const t = useT();
  const me = useMe();
  const [title, setTitle] = useState("");
  const [summary, setSummary] = useState("");
  const [busy, setBusy] = useState(false);
  const titleRef = useRef<HTMLInputElement>(null);
  const navigate = useNavigate();
  const { run } = useIdeaMutations();
  const { data: allIdeas = [] } = useIdeas({ archived: true, limit: 200 });
  const similar = useMemo(
    () => findSimilarIdeas(title, allIdeas),
    [title, allIdeas],
  );

  async function submit(openAfter: boolean) {
    const clean = title.trim();
    if (!clean || busy) return;
    setBusy(true);
    try {
      const created = await run(
        "idea.create",
        {
          title: clean,
          summary: summary.trim() || undefined,
        },
        t("webIdeas.ideeGespeichert", { replace: ideaId(0).replace("0", "") }),
        true,
      );
      if (openAfter) {
        close();
        void navigate({
          to: "/ideen/$ref",
          params: { ref: ideaId(created.num) },
        });
      } else {
        setTitle("");
        setSummary("");
        titleRef.current?.focus();
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void submit(true);
      }}
      className="flex flex-col gap-3.5 px-6 pt-4 pb-6"
    >
      <Input
        ref={titleRef}
        autoFocus
        maxLength={inputLimit("ideaTitle", me.kind)}
        placeholder={t("webIdeas.ideeInEinemSatz")}
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            void submit(false);
          }
        }}
      />
      <Textarea
        placeholder={t("webIdeas.werHatWelchesProblem")}
        value={summary}
        onChange={(e) => setSummary(e.target.value)}
        className="min-h-[68px]"
      />
      {similar.length > 0 && (
        <div className="glass-tile rounded-card px-3.5 py-2.5">
          <p className="mb-1.5 text-eyebrow font-medium text-text-3">
            {t("webIdeas.aehnlicheIdeenBereitsVorhanden")}
          </p>
          <ul className="flex flex-col gap-1">
            {similar.map((item) => (
              <li key={item.id}>
                <Link
                  to="/ideen/$ref"
                  params={{ ref: ideaId(item.num) }}
                  onClick={close}
                  className="flex items-center gap-2 rounded-[8px] px-2 py-1 text-meta text-text transition-colors hover-fine:bg-fill-2"
                >
                  <span className="font-mono text-[12px] text-text-3">
                    {ideaId(item.num)}
                  </span>
                  <span className="min-w-0 flex-1 truncate">{item.title}</span>
                  <Chip
                    tone={
                      item.stage === "verworfen"
                        ? "danger"
                        : item.stage === "geparkt"
                          ? "warn"
                          : "default"
                    }
                    className="h-5 px-2 text-[11.5px]"
                  >
                    {t(stageLabel[item.stage])}
                  </Chip>
                </Link>
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
        <Button variant="ghost" onClick={close}>
          {t("webIdeas.abbrechen")}
        </Button>
        <Button
          variant="secondary"
          disabled={!title.trim() || busy}
          onClick={() => void submit(false)}
        >
          {t("webIdeas.speichernNaechste")}
        </Button>
        <Button
          variant="primary"
          type="submit"
          data-sound="press"
          disabled={!title.trim() || busy}
        >
          {t("webIdeas.festhalten")}
        </Button>
      </div>
    </form>
  );
}
