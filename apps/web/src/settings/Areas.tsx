import {
  useMutation,
  useQueryClient,
  useSuspenseQuery,
} from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import type { OpOutput } from "@zack/core";
import type { Area } from "@zack/core/area-definitions";
import { formatDate } from "@zack/i18n";
import { useId, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { errorText, opWithEvents } from "../lib/api";
import { areasQuery, placeArea } from "../shell/areas";
import { useMe } from "../shell/data";
import { allNav } from "../shell/nav";
import { Button } from "../ui/Button";
import { FieldMessage } from "../ui/Input";
import { toast, undoToast } from "../ui/Toast";
import { Toggle } from "./Toggle";

/** The page an area adds, if it adds one, so switching it on shows the way in. */
const placeOf = (area: Area) =>
  allNav.find((item) => placeArea(item.to) === area);

export function Areas({ done }: { done?: () => void }) {
  const t = useT();
  const { data: list } = useSuspenseQuery({
    ...areasQuery,
    refetchOnMount: done ? true : "always",
  });
  const me = useMe();
  const owner = me.kind === "human" && me.role === "owner";
  const title = useId();
  // Areas switched on in this sitting show the way to their page.
  const [fresh, setFresh] = useState<Area[]>([]);
  const client = useQueryClient();
  const update = useMutation({
    mutationFn: ({ area, enabled }: { area: Area; enabled: boolean }) =>
      opWithEvents("area.set", { area, enabled }),
    onSuccess: ({ data, events }) => {
      client.setQueryData(areasQuery.queryKey, (items) =>
        items?.map((item) =>
          item.id === data.area ? { ...item, enabled: data.enabled } : item,
        ),
      );
      void client.invalidateQueries({ queryKey: ["op"] });
      if (data.enabled) setFresh((current) => [...current, data.area]);
      const area = list.find((item) => item.id === data.area);
      const event = events[0];
      if (event && area)
        undoToast(
          t(data.enabled ? "settings.areaOn" : "settings.areaOff", {
            name: t(`areas.${area.id}Name`),
          }),
          () => {
            void opWithEvents("history.revert", { id: event })
              .then(() => client.invalidateQueries({ queryKey: ["op"] }))
              .catch((error) => toast.error(errorText(error)));
          },
        );
    },
  });
  return (
    <section aria-labelledby={title} className="flex flex-col gap-1">
      <h3 id={title} className="pb-1 text-eyebrow font-semibold text-text-3">
        {t("settings.areas")}
      </h3>
      <p className="text-meta text-text-2">
        {owner ? t("settings.areasOwner") : t("settings.areasMember")}
      </p>
      <div className="divide-y divide-line">
        {list.map((area) => {
          const name = t(`areas.${area.id}Name`);
          const place = fresh.includes(area.id) ? placeOf(area.id) : undefined;
          return (
            <div key={area.id}>
              <Toggle
                label={name}
                hint={t(`areas.${area.id}Description`)}
                detail={
                  done || area.enabled ? undefined : t(`areas.${area.id}Hides`)
                }
                checked={area.enabled}
                disabled={!owner}
                busy={update.isPending}
                onChange={(enabled) => {
                  if (!update.isPending)
                    update.mutate({ area: area.id, enabled });
                }}
                after={
                  area.enabled && place ? (
                    <p className="-mt-1 mb-2 text-meta text-text-2">
                      {t("settings.areaInRail")}{" "}
                      <Link
                        to={place.to}
                        replace={!done}
                        className="rounded-[6px] font-medium text-strom underline-offset-4 outline-none hover-fine:underline focus-visible:outline-solid"
                      >
                        {t("settings.areaOpen", {
                          name: t(`areas.${area.id}Name`),
                        })}
                      </Link>
                    </p>
                  ) : undefined
                }
              />
              {owner && !done && area.slack && (
                <SlackStatus health={area.slack} />
              )}
            </div>
          );
        })}
      </div>
      <FieldMessage>
        {update.error ? errorText(update.error) : null}
      </FieldMessage>
      {done && (
        <div className="flex justify-end">
          <Button variant="primary" onClick={done}>
            {t("settings.areasDone")}
          </Button>
        </div>
      )}
    </section>
  );
}

function SlackTime({ value }: { value: string | null }) {
  const language = useLanguage();
  const t = useT();
  return value ? (
    <time dateTime={value}>
      {formatDate(language, value, {
        dateStyle: "short",
        timeStyle: "short",
      })}
    </time>
  ) : (
    t("settings.slackNever")
  );
}

const slackProblemKeys: Record<string, PlainKey> = {
  unmapped_user: "serverErrors.slackUnmappedUser",
  ai_unavailable: "serverErrors.slackAiUnavailable",
  processing_failed: "serverErrors.slackProcessingFailed",
  slack_auth: "serverErrors.slackAuth",
  slack_permissions: "serverErrors.slackPermissions",
  slack_unavailable: "serverErrors.slackUnavailable",
  slack_api_failed: "serverErrors.slackApiFailed",
  area_disabled: "serverErrors.slackAreaDisabled",
  events_rate_limited: "serverErrors.slackRateLimited",
  body_too_large: "serverErrors.slackBodyTooLarge",
};

function SlackStatus({
  health,
}: {
  health: NonNullable<OpOutput<"area.list">[number]["slack"]>;
}) {
  const t = useT();
  const { configured, workspace, lastEventAt, lastReplyAt, lastProblem } =
    health;
  const problemKey = lastProblem
    ? (slackProblemKeys[lastProblem.reason] ?? "serverErrors.slackUnexpected")
    : null;
  return (
    <dl className="mb-3 grid gap-x-3 gap-y-1 text-meta text-text-2 grid-cols-[auto_1fr]">
      <dt>{t("settings.workspace")}</dt>
      <dd>
        {!configured
          ? t("settings.slackNotConnected")
          : (workspace ?? t("settings.slackUnknown"))}
      </dd>
      <dt>{t("settings.slackLastEvent")}</dt>
      <dd>
        <SlackTime value={lastEventAt} />
      </dd>
      <dt>{t("settings.slackLastReply")}</dt>
      <dd>
        <SlackTime value={lastReplyAt} />
      </dd>
      <dt>{t("settings.slackLastProblem")}</dt>
      <dd>
        {lastProblem && problemKey ? (
          <>
            <SlackTime value={lastProblem.at} /> · {t(problemKey)}
          </>
        ) : (
          t("settings.slackNoProblem")
        )}
      </dd>
    </dl>
  );
}
