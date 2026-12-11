import { useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useEffect, useState } from "react";
import { useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { useMe } from "../shell/data";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { toast } from "../ui/Toast";

/** The fade and sleep periods: a workspace setting only the owner sees, next to what they control. */
export function MemoryPeriods() {
  const me = useMe();
  return me.role === "owner" ? <PeriodsForm /> : null;
}

function PeriodsForm() {
  const t = useT();
  const client = useQueryClient();
  const { data } = useQuery(opQuery("doc.settings", {}));

  const [dormantDays, setDormantDays] = useState("14");
  const [pageDays, setPageDays] = useState("180");
  const [playbookDays, setPlaybookDays] = useState("90");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!data) return;
    setDormantDays(String(data.projectDormantDays));
    setPageDays(String(data.pageVerifyDays));
    setPlaybookDays(String(data.playbookVerifyDays));
  }, [data]);

  if (!data) return null;

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    try {
      await op("doc.settings", {
        projectDormantDays: Math.max(1, Number(dormantDays) || 14),
        pageVerifyDays: Math.max(7, Number(pageDays) || 180),
        playbookVerifyDays: Math.max(7, Number(playbookDays) || 90),
      });
      void client.invalidateQueries({ queryKey: opKey("doc.settings") });
      toast(t("webWiki.gedaechtnisEinstellungenGespeichert"));
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-labelledby="memory-settings" className="flex flex-col gap-3">
      <h3
        id="memory-settings"
        className="text-eyebrow font-semibold text-text-3"
      >
        {t("webWiki.fristenFuerDenGanzen")}
      </h3>

      <form onSubmit={save} className="grid grid-cols-2 gap-3">
        <div className="flex flex-col gap-1 text-[12.5px] text-text-2">
          <label htmlFor="mem-dormant-days">
            {t("webWiki.projektRuhendTage")}
          </label>
          <Input
            id="mem-dormant-days"
            type="number"
            min={1}
            max={365}
            value={dormantDays}
            onChange={(e) => setDormantDays(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1 text-[12.5px] text-text-2">
          <label htmlFor="mem-page-days">
            {t("webWiki.seitenPruefenTage")}
          </label>
          <Input
            id="mem-page-days"
            type="number"
            min={7}
            max={730}
            value={pageDays}
            onChange={(e) => setPageDays(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1 text-[12.5px] text-text-2">
          <label htmlFor="mem-playbook-days">
            {t("webWiki.playbooksPruefenTage")}
          </label>
          <Input
            id="mem-playbook-days"
            type="number"
            min={7}
            max={365}
            value={playbookDays}
            onChange={(e) => setPlaybookDays(e.target.value)}
          />
        </div>
        <div className="col-span-2 flex justify-end">
          <Button type="submit" size="sm" disabled={busy}>
            {busy ? t("settings.saving") : t("webWiki.fristenSpeichern")}
          </Button>
        </div>
      </form>
    </section>
  );
}
