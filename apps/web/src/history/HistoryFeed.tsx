import {
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { formatDate, type Language, t as translate } from "@zack/i18n";
import { memo, useMemo, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { errorText, op, opQuery } from "../lib/api";
import { useTaskIndex } from "../projects/data";
import { clockTime, toDate } from "../projects/time";
import { useActors, useMe, useProjects } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { isoDate } from "../tasks/model";
import { ActorName, Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { EmptyState } from "../ui/EmptyState";
import { FieldMessage } from "../ui/Input";
import { IconChevron, IconHistory, IconUndo } from "../ui/icons";
import { toast } from "../ui/Toast";
import { ChangeDetail } from "./ChangeDetail";
import {
  type Description,
  describe,
  fieldChange,
  type HistoryEvent,
  type Lookup,
  type Target,
} from "./describe";

import { type HistoryFilters, historyQuery } from "./queries";

const viaKey: Record<string, PlainKey> = {
  cli: "webHistory.viaCli",
  mcp: "webHistory.viaMcp",
  api: "webHistory.viaApi",
  slack: "webHistory.viaSlack",
  system: "webHistory.viaSystem",
};

function dayLabel(day: string, now: Date, language: Language) {
  if (day === isoDate(now)) return translate(language, "dates.today");
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (day === isoDate(yesterday)) return translate(language, "dates.yesterday");
  const date = new Date(`${day}T12:00:00`);
  return formatDate(
    language,
    date,
    date.getFullYear() === now.getFullYear()
      ? { weekday: "long", day: "numeric", month: "long" }
      : { weekday: "long", day: "numeric", month: "long", year: "numeric" },
  );
}

type EntryProps = {
  event: HistoryEvent;
  description: Description;
  reverted: boolean;
  onOpen: (target: Target) => void;
  onRevert: (event: HistoryEvent) => void;
};

const Entry = memo(function Entry({
  event,
  description,
  reverted,
  onOpen,
  onRevert,
}: EntryProps) {
  const t = useT();
  const language = useLanguage();
  const actors = useActors();
  const me = useMe();
  const projects = useProjects();
  const [open, setOpen] = useState(false);
  const actor = event.actorId ? actors.byId.get(event.actorId) : undefined;
  const change = fieldChange(
    event,
    {
      actor: (id) => (typeof id === "string" ? actors.byId.get(id) : undefined),
      project: (id) =>
        typeof id === "string" ? projects.byId.get(id) : undefined,
    },
    language,
  );
  const agent = event.actorKind === "agent";
  const automatic = event.op === "sweep";
  const { target } = description;
  // Mirrors what history.revert refuses: a signed-in identity, push
  // subscriptions, agent runs, and source processing (drafts are rejected one
  // by one instead). No button that can only fail.
  const canRevert =
    !reverted &&
    event.undoable !== false &&
    (!["workspace_area", "workspace_settings"].includes(event.entity) ||
      me.role === "owner") &&
    (event.op !== "language.set" ||
      event.entity !== "actor" ||
      event.entityId === me.id) &&
    event.op !== "actor.provision" &&
    event.entity !== "push_subscription" &&
    event.entity !== "agent_run" &&
    event.entity !== "source";
  const via = viaKey[event.via] ? t(viaKey[event.via]) : undefined;
  const owner = event.forOwnerId && actors.byId.get(event.forOwnerId)?.name;
  const delegation =
    event.forOwnerId &&
    (owner
      ? t("taskHandover.forOwner", { owner })
      : t("taskHandover.forOwnPerson"));
  const line = (
    <>
      <span className={reverted ? "text-text-2" : "text-text"}>
        {!automatic && actor && (
          <ActorName
            actor={actor}
            className="mr-1 align-baseline font-medium"
          />
        )}
        {!automatic && !actor && (
          <span className="mr-1 font-medium">
            {event.actor ?? t("webHistory.someone")}
          </span>
        )}
        {event.forOwnerId && event.op === "task.stand"
          ? t("taskHandover.updatedStand")
          : description.text}
        {delegation && ` · ${delegation}`}
      </span>
      {(description.detail || via || reverted) && (
        <span className="mt-0.5 block line-clamp-2 text-meta text-text-3">
          {reverted && (
            <span className="text-text-2">
              {t("webHistory.revertedBadge")} ·{" "}
            </span>
          )}
          {description.detail}
          {description.detail && via && " · "}
          {via}
        </span>
      )}
    </>
  );
  return (
    <li
      className={cx(
        "group relative flex items-start gap-3 rounded-[14px] py-2.5 pr-2 pl-3.5 transition-colors duration-150 hover-fine:bg-fill-1",
        agent &&
          "before:absolute before:top-3 before:bottom-3 before:left-0 before:w-0.5 before:rounded-full before:[background:var(--schimmer-line)]",
        reverted && "opacity-[0.85]",
      )}
    >
      <span className="mt-0.5 shrink-0">
        {automatic || !actor ? (
          <span className="flex size-[26px] items-center justify-center rounded-full bg-fill-2 text-text-2">
            <IconHistory size={13} />
          </span>
        ) : (
          <Avatar actor={actor} size="sm" me={actor.id === me.id} />
        )}
      </span>
      <div className="min-w-0 flex-1">
        {target ? (
          <button
            type="button"
            onClick={() => onOpen(target)}
            className="w-full text-left text-body outline-none after:absolute after:inset-0 after:rounded-card focus-visible:after:outline-2 focus-visible:after:outline-strom"
          >
            {line}
          </button>
        ) : (
          <div className="text-body">{line}</div>
        )}
        {change && open && <ChangeDetail change={change} className="mt-1.5" />}
      </div>
      {change && (
        <button
          type="button"
          aria-expanded={open}
          aria-label={
            open ? t("webHistory.hideChange") : t("webHistory.showChange")
          }
          title={open ? t("webHistory.hideChange") : t("webHistory.showChange")}
          onClick={() => setOpen(!open)}
          className="press relative z-10 -my-0.5 flex size-7 shrink-0 items-center justify-center rounded-full text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-3 hover-fine:text-text focus-visible:outline-solid max-sm:size-11 pointer-coarse:size-11"
        >
          <IconChevron
            size={12}
            className={cx(
              "transition-transform duration-150",
              open && "rotate-90",
            )}
          />
        </button>
      )}
      <time
        dateTime={toDate(event.at).toISOString()}
        suppressHydrationWarning
        className="mt-0.5 shrink-0 text-meta tabular text-text-3"
      >
        {clockTime(event.at, language)}
      </time>
      <span className="flex w-7 shrink-0 justify-center max-sm:w-11 pointer-coarse:w-11">
        {canRevert && (
          <Button
            variant="ghost"
            size="sm"
            square
            aria-label={t("webHistory.undoAction")}
            title={t("webHistory.undoAction")}
            icon={<IconUndo size={14} />}
            onClick={() => onRevert(event)}
            className="relative z-10 -my-0.5 max-sm:min-h-11 pointer-coarse:min-h-11"
          />
        )}
      </span>
    </li>
  );
});

function RevertDialog({
  event,
  sentence,
  onClose,
}: {
  event: HistoryEvent | null;
  sentence: string;
  onClose: () => void;
}) {
  const t = useT();
  const language = useLanguage();
  const client = useQueryClient();
  const revert = useMutation({
    mutationFn: (id: string) => op("history.revert", { id }),
    onSuccess: () => {
      toast(t("webHistory.revertedToast"));
      onClose();
    },
    onSettled: () => client.invalidateQueries({ queryKey: ["op"] }),
  });
  return (
    <Dialog
      open={event !== null}
      onOpenChange={(open) => {
        if (!open) {
          revert.reset();
          onClose();
        }
      }}
      title={t("webHistory.undoDialogTitle")}
      description={sentence}
      className="w-[min(440px,calc(100vw-32px))]"
    >
      <div className="px-5 pt-3 pb-5">
        {revert.error && (
          <div className="mb-3">
            <FieldMessage>{errorText(revert.error, language)}</FieldMessage>
          </div>
        )}
        <p className="text-meta text-text-2">
          {t("webHistory.undoDialogBody")}
        </p>
        <div className="mt-5 flex justify-end gap-2">
          <Button
            variant="ghost"
            onClick={() => {
              revert.reset();
              onClose();
            }}
          >
            {t("webUi.cancel")}
          </Button>
          <Button
            variant="primary"
            disabled={revert.isPending}
            onClick={() => event && revert.mutate(event.id)}
          >
            {t("webHistory.undoAction")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

const ideaIndexQuery = opQuery("idea.list", {
  archived: true,
  drafts: true,
  limit: 500,
});

/**
 * The audit trail, newest first, grouped by day. Humans and agents look
 * different; every entry can be opened and reverted.
 */
export function HistoryFeed(filters: HistoryFilters) {
  const {
    data,
    isPending,
    isError,
    error,
    hasNextPage,
    fetchNextPage,
    isFetchingNextPage,
  } = useInfiniteQuery(historyQuery(filters));
  const me = useMe();
  const person = me.kind === "human" ? me.id : (me.ownerId ?? undefined);
  const actors = useActors();
  const { byId: projects } = useProjects();
  const tasks = useTaskIndex();
  const { data: ideaList } = useQuery(ideaIndexQuery);
  const ideas = useMemo(
    () =>
      new Map<string, { num: number; title: string }>(
        (ideaList ?? []).map((item) => [
          item.id,
          { num: item.num, title: item.title },
        ]),
      ),
    [ideaList],
  );
  const openTask = useOpenTask();
  const navigate = useNavigate();
  const t = useT();
  const language = useLanguage();
  const [reverting, setReverting] = useState<HistoryEvent | null>(null);
  const [now] = useState(() => new Date());

  const events = useMemo(() => {
    const all = data?.pages.flat() ?? [];
    // A successful reveal or fetch records its attempt too; show the outcome once.
    return all.filter(
      (event, index) =>
        event.keys?.action !== "attempt" ||
        !all
          .slice(Math.max(0, index - 3), index)
          .some(
            (newer) =>
              newer.actorId === event.actorId &&
              (newer.op === "key.fetch" || newer.op === "key.reveal"),
          ),
    );
  }, [data]);
  const lookup = useMemo<Lookup>(() => {
    const byId = new Map(events.map((e) => [e.id, e]));
    return {
      task: (id) => (typeof id === "string" ? tasks.get(id) : undefined),
      project: (id) => (typeof id === "string" ? projects.get(id) : undefined),
      actor: (id) => (typeof id === "string" ? actors.byId.get(id) : undefined),
      idea: (id) => (typeof id === "string" ? ideas.get(id) : undefined),
      event: (id) => byId.get(id),
      me: person,
      language,
    };
  }, [events, tasks, projects, actors, ideas, person, language]);
  const days = useMemo(() => {
    const groups = new Map<string, HistoryEvent[]>();
    for (const event of events) {
      const day = isoDate(toDate(event.at));
      groups.set(day, [...(groups.get(day) ?? []), event]);
    }
    return [...groups];
  }, [events]);

  const onOpen = (target: Target) => {
    if (target.to === "task") openTask(target.num);
    else if (target.to === "doc")
      void navigate({ to: "/wiki/$slug", params: { slug: target.slug } });
    else if (target.to === "idea")
      void navigate({ to: "/ideen/$ref", params: { ref: `I-${target.num}` } });
    else
      void navigate({
        to: "/projekte/$slug",
        params: { slug: target.slug },
        search: target.timeline ? { tab: "timeline" } : {},
      });
  };

  if (isPending) return <div className="min-h-48" />;
  if (isError && !data)
    return <EmptyState>{errorText(error, language)}</EmptyState>;
  if (!days.length)
    return (
      <EmptyState hint={t("webHistory.emptyHint")}>
        {filters.query || filters.lastWeek
          ? t("webHistory.emptyFiltered")
          : filters.agentsOnly
            ? t("webHistory.emptyAgents")
            : t("webHistory.emptyAll")}
      </EmptyState>
    );

  const sentence = (event: HistoryEvent) => {
    const who = event.actorId ? actors.byId.get(event.actorId) : undefined;
    const name = who
      ? who.kind === "agent"
        ? who.handle
        : who.name
      : (event.actor ?? t("webHistory.someone"));
    const text = describe(event, lookup, language).text;
    return event.op === "sweep" ? text : `${name} ${text}`;
  };

  return (
    <>
      <div className="flex flex-col gap-6">
        {days.map(([day, list]) => (
          <section
            key={day}
            aria-label={dayLabel(day, now, language)}
            className="[content-visibility:auto] [contain-intrinsic-size:auto_400px]"
          >
            <h2 className="px-3.5 pb-1.5 text-eyebrow font-semibold text-text-2">
              {dayLabel(day, now, language)}
            </h2>
            <ul className="flex flex-col gap-0.5">
              {list.map((event) => (
                <Entry
                  key={event.id}
                  event={event}
                  description={describe(event, lookup, language)}
                  reverted={event.reverted}
                  onOpen={onOpen}
                  onRevert={setReverting}
                />
              ))}
            </ul>
          </section>
        ))}
      </div>
      <div className="mt-6 flex justify-center">
        {hasNextPage && (
          <Button
            variant="ghost"
            disabled={isFetchingNextPage}
            onClick={() => void fetchNextPage()}
          >
            {isFetchingNextPage
              ? t("webTasks.loading")
              : t("webHistory.loadOlder")}
          </Button>
        )}
      </div>
      <RevertDialog
        event={reverting}
        sentence={reverting ? sentence(reverting) : ""}
        onClose={() => setReverting(null)}
      />
    </>
  );
}

const agentsValue = "__agents";

/**
 * One select for "whose changes": everyone, only agents, one person or one
 * agent. Agents are listed by their handle, never by a shared glyph.
 */
export function HistoryFilter({
  actor,
  agentsOnly,
  onChange,
}: {
  actor?: string;
  agentsOnly: boolean;
  onChange: (next: { actor?: string; agentsOnly: boolean }) => void;
}) {
  const t = useT();
  const actors = useActors();
  const value = actor ?? (agentsOnly ? agentsValue : "");
  return (
    <select
      aria-label={t("webHistory.filterByPerson")}
      value={value}
      className="select-capsule max-w-full"
      onChange={(event) => {
        const next = event.currentTarget.value;
        if (next === agentsValue) onChange({ agentsOnly: true });
        else onChange({ actor: next || undefined, agentsOnly: false });
      }}
    >
      <option value="">{t("webHistory.allPeople")}</option>
      <option value={agentsValue}>{t("webHistory.agentsOnly")}</option>
      <optgroup label={t("labels.people")}>
        {actors.humans.map((person) => (
          <option key={person.id} value={person.handle}>
            {person.name}
          </option>
        ))}
      </optgroup>
      {actors.agents.length > 0 && (
        <optgroup label={t("labels.agents")}>
          {actors.agents.map((agent) => (
            <option key={agent.id} value={agent.handle}>
              {agent.handle}
            </option>
          ))}
        </optgroup>
      )}
    </select>
  );
}
