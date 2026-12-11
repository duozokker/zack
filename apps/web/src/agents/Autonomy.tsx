import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { OpInput } from "@zack/core";
import { useId } from "react";
import { type PlainKey, useT } from "../i18n";
import { op } from "../lib/api";
import { useMe } from "../shell/data";

type Preset = OpInput<"agent.autonomy">["preset"];
const autonomyLabels: Record<Preset, PlainKey> = {
  self: "webAgents.autonomyAll",
  safe: "webAgents.autonomySafe",
  approval: "webAgents.autonomyApproval",
};

export function AutonomyLabel({ preset }: { preset: Preset }) {
  const t = useT();
  return <>{t(autonomyLabels[preset])}</>;
}

export function Autonomy() {
  const me = useMe();
  const t = useT();
  const client = useQueryClient();
  const explanation = useId();
  const current = me.autonomyPreset ?? "safe";
  const save = useMutation({
    mutationFn: (preset: Preset) => op("agent.autonomy", { preset }),
    onSuccess: () => client.invalidateQueries({ queryKey: ["op"] }),
  });
  return (
    <div className="glass-tile grid gap-2 rounded-[18px] p-4">
      <label className="grid gap-2">
        <span className="font-semibold">{t("webAgents.whatCanAgentsDo")}</span>
        <select
          aria-describedby={explanation}
          className="well min-h-10 min-w-0 w-full rounded-xl px-2 text-base"
          value={current}
          disabled={save.isPending}
          onChange={(event) => {
            const preset = event.target.value;
            if (preset === "safe" || preset === "self" || preset === "approval")
              save.mutate(preset);
          }}
        >
          <option value="self">{t(autonomyLabels.self)}</option>
          <option value="safe">{t("webAgents.autonomySafeShort")}</option>
          <option value="approval">{t(autonomyLabels.approval)}</option>
        </select>
      </label>
      <p id={explanation} className="text-meta text-text-2">
        {t("webAgents.autonomySafeHint")}
      </p>
      {current === "approval" && (
        <p className="text-meta text-text-2">
          {t("memoryUpkeep.approvalNote")}
        </p>
      )}
      {save.isError && <p role="alert">{t("webAgents.ruleFailed")}</p>}
    </div>
  );
}
