import { createFileRoute, Link } from "@tanstack/react-router";
import { compareText, t as translate } from "@zack/i18n";
import { useEffect, useMemo, useRef, useState } from "react";
import { Invitations } from "../../access/Invitations";
import { useLanguage, useT } from "../../i18n";
import { opQuery } from "../../lib/api";
import { useAreaOn } from "../../shell/areas";
import { useActors, useMe, useProjects } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { useOpenTask } from "../../shell/shell-state";
import { TeamRuns } from "../../tasks/AgentRuns";
import type { Actor, TaskCard, TaskFilter } from "../../tasks/model";
import { usePanelStep } from "../../tasks/panel-step";
import { useTasks } from "../../tasks/queries";
import {
  bindTaskDrag,
  dropClass,
  type TaskDrop,
  useTaskDrop,
} from "../../tasks/task-drag";
import {
  SelectionContext,
  useListSelection,
  useTaskSelection,
} from "../../tasks/useTaskSelection";
import { PersonTimer } from "../../time/Timer";
import { Avatar } from "../../ui/Avatar";
import { Bead } from "../../ui/Bead";
import { cx } from "../../ui/cx";
import { Fold } from "../../ui/Fold";

const open: TaskFilter = {
  statuses: ["backlog", "todo", "doing", "review"],
  limit: 500,
};
/** "Als Nächstes" shows this many; the rest is a link to Alle. */
const NEXT = 3;

export const Route = createFileRoute("/_app/team")({
  loader: ({ context: { queryClient } }) =>
    queryClient.query(opQuery("task.list", open)),
  head: ({ match }) => ({
    meta: [
      { title: translate(match.context.language, "webRoutes.teamPageTitle") },
    ],
  }),
  component: Team,
});

type Work = {
  doing: TaskCard[];
  next: TaskCard[];
  blocked: TaskCard[];
  review: TaskCard[];
  open: number;
  backlog: number;
};

function workOf(tasks: TaskCard[]): Work {
  const active = tasks.filter((t) => t.status !== "backlog");
  return {
    doing: active.filter((t) => t.status === "doing" && !t.blocker),
    next: active.filter((t) => t.status === "todo" && !t.blocker),
    blocked: active.filter((t) => t.blocker),
    review: active.filter((t) => t.status === "review" && !t.blocker),
    open: active.length,
    backlog: tasks.length - active.length,
  };
}

const personDrop = (actor: Actor): TaskDrop => ({
  kind: "person",
  handle: actor.handle,
  name: actor.kind === "agent" ? actor.handle : actor.name,
  agent: actor.kind === "agent",
});

/**
 * Who is doing what right now: one block per person, their agents inside.
 * A task dropped on a person (or an agent's line) is assigned to them.
 */
function Team() {
  const t = useT();
  const language = useLanguage();
  const { tasks } = useTasks(open);
  const actors = useActors();
  const me = useMe();
  const byActor = useMemo(() => {
    const map = new Map<string, TaskCard[]>();
    for (const task of tasks)
      if (task.assignee)
        map.set(task.assignee, [...(map.get(task.assignee) ?? []), task]);
    return map;
  }, [tasks]);
  const [active, setActive] = useState<string | null>(null);
  const people = [...actors.humans].sort(
    (a, b) =>
      Number(b.role === "owner") - Number(a.role === "owner") ||
      compareText(language, a.name, b.name),
  );
  const ownerless = actors.agents.filter(
    (agent) => !people.some((person) => person.id === agent.ownerId),
  );
  const unassigned = tasks.filter(
    (item) => !item.assignee && item.status !== "backlog",
  );
  const doingCount = tasks.filter((item) => item.status === "doing").length;
  const reviewCount = tasks.filter((item) => item.status === "review").length;

  return (
    <PageColumn wide>
      <PageHeader
        title={t("nav.team")}
        meta={
          <span className="tabular">
            {t("webRoutes.teamDoingCount", { count: doingCount })}
            {reviewCount > 0 && (
              <>
                <span className="px-1.5 text-text-3">·</span>
                {t("webRoutes.teamReviewCount", { count: reviewCount })}
              </>
            )}
            {unassigned.length > 0 && (
              <>
                <span className="px-1.5 text-text-3">·</span>
                {t("webRoutes.teamUnassignedCount", {
                  count: unassigned.length,
                })}
              </>
            )}
          </span>
        }
      />
      <TeamRuns />
      <div className="gap-4 lg:columns-2">
        {people.map((person) => (
          <PersonBlock
            active={active === person.id}
            activate={() => setActive(person.id)}
            key={person.id}
            person={person}
            me={person.handle === me.handle}
            work={workOf(byActor.get(person.handle) ?? [])}
            agents={actors.agents
              .filter((agent) => agent.ownerId === person.id)
              .map((agent) => ({
                agent,
                work: workOf(byActor.get(agent.handle) ?? []),
              }))}
          />
        ))}
        {ownerless.map((agent) => (
          <PersonBlock
            active={active === agent.id}
            activate={() => setActive(agent.id)}
            key={agent.id}
            person={agent}
            me={false}
            work={workOf(byActor.get(agent.handle) ?? [])}
            agents={[]}
          />
        ))}
      </div>
      <Invitations />
    </PageColumn>
  );
}

function Counts({ work, handle }: { work: Work; handle: string }) {
  const t = useT();
  return (
    <Link
      to="/alle"
      search={{ wer: handle }}
      className="tabular shrink-0 rounded-full bg-fill-1 px-3 py-1 text-meta font-medium text-text outline-none transition-colors duration-150 hover-fine:bg-fill-3 focus-visible:outline-solid"
    >
      {t("webProjects.openCount", { count: work.open })}
      {work.backlog > 0 && (
        <span className="font-normal text-text-2 max-sm:hidden">
          {" · "}
          {t("webRoutes.teamBacklogCount", { count: work.backlog })}
        </span>
      )}
    </Link>
  );
}

function PersonBlock({
  active,
  activate,
  person,
  me,
  work,
  agents,
}: {
  active: boolean;
  activate: () => void;
  person: Actor;
  me: boolean;
  work: Work;
  agents: { agent: Actor; work: Work }[];
}) {
  const t = useT();
  const agent = person.kind === "agent";
  const lead =
    work.doing.length + work.blocked.length === 0
      ? work.next.slice(0, NEXT)
      : [];
  const rest = work.next.slice(lead.length);
  const [expanded, setExpanded] = useState(false);
  const [cursor, setCursor] = useState<number | null>(null);
  const rows = [
    ...work.doing,
    ...work.blocked,
    ...lead,
    ...(expanded ? [...work.review, ...rest.slice(0, NEXT)] : []),
    ...agents.flatMap(
      ({ work }) => work.doing[0] ?? work.blocked[0] ?? work.next[0] ?? [],
    ),
  ];
  const multi = useTaskSelection(
    rows,
    cursor,
    (num) => {
      setCursor(num);
      document.querySelector<HTMLElement>(`[data-team-task="${num}"]`)?.focus();
    },
    active,
    person.id,
  );
  usePanelStep(
    rows.map((task) => task.num),
    { enabled: active, onStep: setCursor },
  );
  const drop = useTaskDrop(personDrop(person));
  const content = (
    <section
      onFocus={(event) => {
        activate();
        const num =
          event.target.closest<HTMLElement>("[data-team-task]")?.dataset
            .teamTask;
        if (num) setCursor(Number(num));
      }}
      ref={drop.ref}
      aria-label={agent ? person.handle : person.name}
      className={cx(
        "glass-tile mb-4 break-inside-avoid rounded-[22px] p-5 transition-[background-color,box-shadow] duration-150 max-sm:p-[18px]",
        dropClass[drop.phase],
      )}
    >
      <header className="flex items-center gap-3 pb-4">
        <Avatar actor={person} size="lg" me={me} />
        <div className="min-w-0 flex-1">
          <h2
            className={cx(
              "truncate text-title font-semibold",
              agent && "font-mono text-[14.5px]",
            )}
          >
            <Link
              to="/alle"
              search={{ wer: person.handle }}
              className="rounded-[6px] outline-none hover-fine:underline focus-visible:outline-solid"
            >
              {agent ? person.handle : person.name}
            </Link>
          </h2>
          <p className="truncate text-meta text-text-2">
            {!agent && !person.signedIn
              ? t("webRoutes.teamNotSignedIn")
              : work.doing.length
                ? agent
                  ? t("webRoutes.teamAgent")
                  : `@${person.handle}`
                : work.open
                  ? t("webRoutes.teamNothingInProgress")
                  : t("webProjects.noneOpen")}
          </p>
        </div>
        <Counts work={work} handle={person.handle} />
      </header>

      <div className="flex flex-col gap-4">
        <EnabledPersonTimer handle={person.handle} />
        <Group label={t("webRoutes.teamNow")} tasks={work.doing} />
        <Group label={t("webViews.blocked")} tasks={work.blocked} tone="warn" />
        {/* Nothing running and nothing stuck: what comes next is the answer. */}
        <Group label={t("webRoutes.teamNext")} tasks={lead} />
        {rest.length + work.review.length > 0 && (
          <Fold
            onOpenChange={setExpanded}
            summary={t("webRoutes.teamMoreOpen", {
              count: rest.length + work.review.length,
            })}
          >
            <div className="flex flex-col gap-4 pt-2">
              <Group
                label={t("labels.statusReview")}
                tasks={work.review}
                tone="gold"
              />
              <Group
                label={t("webRoutes.teamNext")}
                tasks={rest.slice(0, NEXT)}
                more={
                  rest.length > NEXT
                    ? { count: rest.length - NEXT, handle: person.handle }
                    : undefined
                }
              />
            </div>
          </Fold>
        )}
      </div>

      {agents.length > 0 && (
        <div className="relative mt-5 flex flex-col gap-3 rounded-[14px] bg-lane p-3.5 before:absolute before:inset-y-3 before:left-0 before:w-0.5 before:rounded-full before:[background:var(--schimmer-line)]">
          {agents.map(({ agent: bot, work: botWork }) => (
            <AgentLine key={bot.id} agent={bot} work={botWork} />
          ))}
        </div>
      )}
    </section>
  );
  return (
    <SelectionContext.Provider value={multi}>
      {content}
      {active && multi.bar}
    </SelectionContext.Provider>
  );
}

/** An agent under its owner: what it works on now, or what comes next. */
function AgentLine({ agent, work }: { agent: Actor; work: Work }) {
  const t = useT();
  const now = work.doing[0] ?? work.blocked[0] ?? work.next[0];
  const drop = useTaskDrop(personDrop(agent));
  return (
    <div
      ref={drop.ref}
      className={cx(
        "-m-1.5 flex flex-col gap-1.5 rounded-[12px] p-1.5 transition-[background-color,box-shadow] duration-150",
        dropClass[drop.phase],
      )}
    >
      <div className="flex items-center gap-2.5">
        <Avatar actor={agent} size="sm" />
        <span className="min-w-0 flex-1 truncate font-mono text-[13.5px] font-medium text-text">
          {agent.handle}
        </span>
        <Counts work={work} handle={agent.handle} />
      </div>
      {now ? (
        <div className="pl-[36px]">
          <TaskLine
            task={now}
            prefix={
              work.doing[0] === now
                ? t("webRoutes.teamNow")
                : work.blocked[0] === now
                  ? t("webViews.blocked")
                  : t("webRoutes.teamNext")
            }
            tone={now.blocker ? "warn" : undefined}
          />
        </div>
      ) : (
        <p className="pl-[36px] text-meta text-text-2">
          {t("webRoutes.teamWaitingForWork")}
        </p>
      )}
    </div>
  );
}

function Group({
  label,
  tasks,
  tone,
  more,
}: {
  label: string;
  tasks: TaskCard[];
  tone?: "warn" | "gold";
  more?: { count: number; handle: string };
}) {
  const t = useT();
  if (!tasks.length) return null;
  return (
    <div>
      <h3
        className={cx(
          "pb-1 text-eyebrow font-semibold",
          tone === "warn"
            ? "text-bernstein"
            : tone === "gold"
              ? "text-glut-ink"
              : "text-text-3",
        )}
      >
        {label}
      </h3>
      <ul className="flex flex-col">
        {tasks.map((task) => (
          <li key={task.num}>
            <TaskLine task={task} tone={tone} />
          </li>
        ))}
      </ul>
      {more && (
        <Link
          to="/alle"
          search={{ wer: more.handle, status: "todo" }}
          className="mt-0.5 -ml-2 inline-block rounded-control px-2 py-1 text-meta font-medium text-text-2 outline-none hover-fine:text-text focus-visible:outline-solid"
        >
          {t("webRoutes.teamMore", { count: more.count })}
        </Link>
      )}
    </div>
  );
}

function TaskLine({
  task,
  tone,
  prefix,
}: {
  task: TaskCard;
  tone?: "warn" | "gold";
  prefix?: string;
}) {
  const t = useT();
  const multi = useListSelection();
  const openTask = useOpenTask();
  const projects = useProjects();
  const me = useMe();
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (ref.current && me.kind === "human")
      return bindTaskDrag(ref.current, task, {
        current: multi?.current,
        members: multi?.ids.has(task.num) ? multi.selected : undefined,
      });
  }, [task, me.kind, multi]);
  const project = task.project ? projects.bySlug.get(task.project) : undefined;
  return (
    <button
      ref={ref}
      type="button"
      data-team-task={task.num}
      aria-pressed={multi?.ids.has(task.num)}
      onContextMenu={(event) => multi?.contextMenu(event, task.num)}
      onClick={(event) => {
        if (!multi?.click(event, task.num)) openTask(task.num);
      }}
      className="press aria-pressed:bg-fill-2 group relative -mx-2 flex w-[calc(100%+16px)] min-w-0 flex-col rounded-[10px] px-2 py-[7px] text-left outline-none transition-colors duration-150 hover-fine:bg-fill-2 focus-visible:outline-solid"
    >
      <span className="flex w-full min-w-0 items-center gap-2">
        {task.priority === "high" && !task.blocker && (
          <span
            role="img"
            aria-label={t("webViews.highPriority")}
            className="edge-glut h-3.5 w-[3px] shrink-0 rounded-full"
          />
        )}
        {prefix && (
          <span className="shrink-0 text-meta text-text-2">{prefix}</span>
        )}
        <span className="min-w-0 flex-1 truncate text-body font-medium text-text">
          {task.title}
        </span>
        {project && (
          <span className="flex max-w-[40%] shrink-0 items-center gap-1.5 text-meta text-text-2 max-sm:hidden">
            <Bead hue={projects.hue(project.slug)} />
            <span className="truncate">{project.name}</span>
          </span>
        )}
      </span>
      {task.blocker && tone === "warn" && (
        <span className="truncate text-meta text-bernstein">
          {task.blocker}
        </span>
      )}
    </button>
  );
}

function EnabledPersonTimer({ handle }: { handle: string }) {
  return useAreaOn("time") ? <PersonTimer handle={handle} /> : null;
}
