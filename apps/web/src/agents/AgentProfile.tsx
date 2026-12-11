import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Actor } from "@zack/core";
import { fieldLimits } from "@zack/core/text-limits";
import { useId } from "react";
import { type PlainKey, useT } from "../i18n";
import { op, opKey } from "../lib/api";
import { useAreaOn } from "../shell/areas";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";

type Profile = Actor["capabilityProfile"];
const tags = (value: FormDataEntryValue | null) =>
  String(value ?? "")
    .split(/[\s,]+/)
    .filter(Boolean);

const actionLabels = {
  "move-money": "webAgents.moveMoney",
  "send-external": "webAgents.sendExternal",
  delete: "webAgents.delete",
  other: "webAgents.otherIrreversible",
  "run-task": "webAgents.runnerTasks",
} as const satisfies Record<string, PlainKey>;
const actionKinds = Object.keys(actionLabels) as (keyof typeof actionLabels)[];

function AgentActionPolicy({
  handle,
  policy,
  preset,
}: {
  handle: string;
  policy: Actor["actionPolicy"];
  preset: NonNullable<Actor["autonomyPreset"]>;
}) {
  const t = useT();
  const runner = useAreaOn("runner");
  const keys = useAreaOn("keys");
  const client = useQueryClient();
  const save = useMutation({
    mutationFn: (
      input: Omit<import("@zack/core").OpInput<"agent.action-policy">, "agent">,
    ) => op("agent.action-policy", { agent: handle, ...input }),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: opKey("actor.list") }),
  });
  return (
    <div className="mt-4 grid gap-2">
      {actionKinds
        .filter((kind) => kind !== "run-task" || runner)
        .map((actionKind) => (
          <label
            key={actionKind}
            className="flex flex-wrap items-center justify-between gap-2"
          >
            {t(actionLabels[actionKind])}
            <select
              className="well min-h-10 rounded-xl px-2 text-base"
              disabled={save.isPending}
              value={
                policy?.[actionKind] === "never"
                  ? "never"
                  : preset === "approval"
                    ? "approval"
                    : (policy?.[actionKind] ??
                      (preset === "self"
                        ? "self"
                        : actionKind === "move-money"
                          ? "never"
                          : actionKind === "delete"
                            ? "approval"
                            : "self"))
              }
              onChange={(event) => {
                const mode = event.target.value;
                if (mode === "self" || mode === "approval" || mode === "never")
                  save.mutate({ actionKind, mode });
              }}
            >
              <option value="self" disabled={preset === "approval"}>
                {t("webAgents.modeSelf")}
              </option>
              <option value="approval">{t("webAgents.modeApproval")}</option>
              <option value="never">{t("webAgents.modeNever")}</option>
            </select>
          </label>
        ))}
      {keys && (
        <p className="text-meta text-text-3">{t("webAgents.keysPolicy")}</p>
      )}
      {save.isError && <p role="alert">{t("webAgents.actionRuleFailed")}</p>}
    </div>
  );
}

export function AgentProfile({
  handle,
  profile,
  policy,
  preset,
}: {
  handle: string;
  profile: Profile;
  policy: Actor["actionPolicy"];
  preset: NonNullable<Actor["autonomyPreset"]>;
}) {
  const t = useT();
  const client = useQueryClient();
  const id = useId();
  const save = useMutation({
    mutationFn: (form: FormData) =>
      op("agent.profile", {
        agent: handle,
        description: String(form.get("description") ?? ""),
        tags: tags(form.get("tags")),
        allowed: tags(form.get("allowed")),
      }),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: opKey("actor.list") }),
  });
  return (
    <details className="px-2 py-2">
      <summary className="cursor-pointer text-meta text-text-2">
        {t("webAgents.capabilitiesAndApprovals")}
      </summary>
      <form
        key={JSON.stringify(profile)}
        className="mt-3 grid gap-2"
        action={(fields) => save.mutate(fields)}
      >
        <label htmlFor={`${id}-description`} className="grid gap-1">
          {t("webAgents.capabilityDescription")}
          <Input
            id={`${id}-description`}
            name="description"
            defaultValue={profile?.description}
            maxLength={fieldLimits.agentProfile}
            required
          />
        </label>
        <label htmlFor={`${id}-tags`} className="grid gap-1">
          {t("webAgents.capabilityTags")}
          <Input
            id={`${id}-tags`}
            name="tags"
            defaultValue={profile?.tags.join(" ")}
          />
        </label>
        <label htmlFor={`${id}-allowed`} className="grid gap-1">
          {t("webAgents.allowedCapabilities")}
          <Input
            id={`${id}-allowed`}
            name="allowed"
            defaultValue={profile?.allowed.join(" ")}
          />
        </label>
        <Button
          type="submit"
          className="justify-self-start"
          disabled={save.isPending}
        >
          {t("webAgents.save")}
        </Button>
        {save.isError && <p role="alert">{t("webAgents.checkProfile")}</p>}
        {save.isSuccess && <p role="status">{t("webAgents.saved")}</p>}
      </form>
      <AgentActionPolicy handle={handle} policy={policy} preset={preset} />
    </details>
  );
}
