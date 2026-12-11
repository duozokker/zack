import { and, eq, inArray, isNull, or, sql } from "drizzle-orm";
import { z } from "zod";
import { readAreas } from "../areas.ts";
import type { NextCall } from "../contract.ts";
import { requireRecordChange } from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { getFile } from "../files.ts";
import { sourceVisible } from "../meetings/visibility.ts";
import { protectTime } from "../time/deletion.ts";
import { clientRef, getClient } from "../time/master.ts";
import { defineOp, type RunContext } from "./define.ts";
import {
  planProjectReferences,
  planSourceReferences,
  projectDependencies,
  projectDependencyCounts,
} from "./delete-portfolio.ts";
import { blocked, counted, Deletion, dryRun } from "./deletion.ts";
import {
  getDoc,
  getProject,
  getTask,
  human,
  owner,
  projectRef,
  recordId,
  slug,
  stamp,
  type Task,
  taskRef,
} from "./fields.ts";

type Doc = typeof s.doc.$inferSelect;
type Project = typeof s.project.$inferSelect;
const taskLabel = (t: Task) => `Z-${t.num}`;
const slugLabel = (row: { slug: string }) => row.slug;
const ids = <T extends { id: string }>(rows: T[]) => rows.map(({ id }) => id);

async function taskDependencies(
  ctx: RunContext,
  tasks: Task[],
  sources: string[] = [],
) {
  const taskIds = ids(tasks);
  const [comments, links, runs, timeline, templates, routineRuns, requests] =
    await Promise.all([
      ctx.db.query.comment.findMany({
        where: inArray(s.comment.taskId, taskIds),
      }),
      ctx.db.query.taskLink.findMany({
        where: or(
          inArray(s.taskLink.fromId, taskIds),
          inArray(s.taskLink.toId, taskIds),
        ),
      }),
      ctx.db.query.agentRun.findMany({
        where: inArray(s.agentRun.taskId, taskIds),
      }),
      ctx.db.query.timelineEntry.findMany({
        where: or(
          inArray(s.timelineEntry.taskId, taskIds),
          inArray(s.timelineEntry.sourceId, sources),
        ),
      }),
      ctx.db.query.timeWeek.findMany({
        where: sql`jsonb_array_length(${s.timeWeek.templateRows}) > 0`,
      }),
      ctx.db.query.routineRun.findMany({
        where: inArray(s.routineRun.taskId, taskIds),
      }),
      ctx.db.query.request.findMany({
        where: inArray(s.request.taskId, taskIds),
      }),
    ]);
  const inbox = await ctx.db.query.inboxItem.findMany({
    where: or(
      inArray(s.inboxItem.taskId, taskIds),
      inArray(s.inboxItem.commentId, ids(comments)),
    ),
  });
  const secrets = await ctx.db.query.requestSecret.findMany({
    where: inArray(s.requestSecret.requestId, ids(requests)),
  });
  return {
    comments,
    links,
    runs,
    timeline,
    inbox,
    templates,
    routineRuns,
    requests,
    secrets,
  };
}

function checkSources(sources: (typeof s.source.$inferSelect)[]) {
  const processing = sources.filter(({ status }) => status === "processing");
  if (processing.length)
    blocked(
      "Wait for extraction to finish before deleting the source.",
      [counted("processing sources", ids(processing))],
      processing
        .slice(0, 5)
        .map(({ id }) => ({ op: "source.get", input: { id } })),
    );
}

function checkRuns(runs: (typeof s.agentRun.$inferSelect)[]) {
  const active = runs.filter(
    ({ state, workerId, endedAt }) =>
      state === "running" || (workerId && state === "needs_input" && !endedAt),
  );
  if (active.length)
    blocked(
      "Cancel or finish active runs before changing their tasks.",
      [counted("active runs", ids(active))],
      active.slice(0, 5).map(({ id }) => ({ op: "run.cancel", input: { id } })),
    );
}

function templatePlan(
  ctx: RunContext,
  plan: Deletion,
  weeks: (typeof s.timeWeek.$inferSelect)[],
  taskIds: string[],
  projectIds: string[],
  target?: string,
) {
  const removed: string[] = [];
  const moved: string[] = [];
  const changed = weeks.flatMap((week) => {
    const rows = week.templateRows.flatMap((row) => {
      if (row.projectId && projectIds.includes(row.projectId)) {
        if (!target) {
          removed.push(week.id);
          return [];
        }
        moved.push(week.id);
        return [
          {
            ...row,
            projectId: target,
            taskId:
              row.taskId && taskIds.includes(row.taskId) ? row.taskId : null,
          },
        ];
      }
      if (row.taskId && taskIds.includes(row.taskId)) {
        moved.push(week.id);
        return target
          ? [{ ...row, projectId: target }]
          : [{ ...row, taskId: null }];
      }
      return [row];
    });
    return JSON.stringify(rows) === JSON.stringify(week.templateRows)
      ? []
      : [{ week, rows }];
  });
  if (changed.length) owner(ctx);
  const apply = async () => {
    for (const { week, rows } of changed)
      await ctx.audit.update("time_week", week, { templateRows: rows });
  };
  plan.add("deleted", "timesheet template rows", removed, apply);
  plan.add(
    "moved",
    "timesheet template rows",
    moved,
    removed.length ? undefined : apply,
  );
}

async function taskGraphPlan(
  ctx: RunContext,
  plan: Deletion,
  tasks: Task[],
  deps: Awaited<ReturnType<typeof taskDependencies>>,
  timeline: (typeof s.timelineEntry.$inferSelect)[],
) {
  const areas = await readAreas(ctx.db);
  if (!areas.runner) {
    const receipts = await ctx.db.query.workerDelivery.findMany({
      where: inArray(s.workerDelivery.taskId, ids(tasks)),
    });
    for (const row of receipts)
      await requireRecordChange(
        ctx.db,
        async () => areas,
        "worker_delivery",
        row,
        null,
      );
  }
  plan.remove(
    "inbox_item",
    deps.inbox.filter((item) => item.requestId),
    undefined,
    true,
  );
  plan.remove(
    "inbox_item",
    deps.inbox.filter((item) => !item.requestId),
  );
  if (deps.requests.length)
    plan.irreversible(
      "Linked requests and private deliveries cannot be restored.",
    );
  plan.remove("request_secret", deps.secrets, undefined, true);
  plan.remove("request", deps.requests, undefined, true);
  plan.remove("comment", deps.comments);
  plan.remove("task_link", deps.links);
  plan.remove("agent_run", deps.runs);
  plan.remove("timeline", timeline);
  plan.add(
    "moved",
    "routine runs detached from task",
    ids(deps.routineRuns),
    async () => {
      for (const existing of deps.routineRuns) {
        const run = await ctx.db.query.routineRun.findFirst({
          where: eq(s.routineRun.id, existing.id),
        });
        if (run)
          await ctx.audit.update("routine_run", run, {
            taskId: null,
            skipped: "reverted",
          });
      }
    },
  );
  plan.remove("task", tasks, taskLabel);
}

function childFirst<T extends { id: string; parentId: string | null }>(
  rows: T[],
) {
  const children = new Map<string | null, T[]>();
  const set = new Set(ids(rows));
  for (const row of rows) {
    const parent = row.parentId && set.has(row.parentId) ? row.parentId : null;
    const siblings = children.get(parent) ?? [];
    siblings.push(row);
    children.set(parent, siblings);
  }
  const sorted: T[] = [];
  const stack = [...(children.get(null) ?? [])];
  while (stack.length) {
    const row = stack.pop();
    if (!row) break;
    sorted.push(row);
    stack.push(...(children.get(row.id) ?? []));
  }
  if (sorted.length !== rows.length)
    validation("Resolve the parent cycle before deleting.");
  return sorted.reverse();
}

async function docsPlan(ctx: RunContext, plan: Deletion, documents: Doc[]) {
  plan.remove(
    "doc_pin",
    await ctx.db.query.docPin.findMany({
      where: inArray(s.docPin.docId, ids(documents)),
    }),
  );
  plan.remove(
    "doc_version",
    await ctx.db.query.docVersion.findMany({
      where: inArray(s.docVersion.docId, ids(documents)),
    }),
  );
  plan.remove("doc", childFirst(documents), slugLabel);
}

async function descendantDocs(ctx: RunContext, root: Doc) {
  const all = [root];
  let parents = [root.id];
  const seen = new Set(parents);
  while (parents.length) {
    const children = await ctx.db.query.doc.findMany({
      where: inArray(s.doc.parentId, parents),
    });
    parents = [];
    for (const child of children) {
      if (seen.has(child.id))
        validation("Resolve the document parent cycle before deleting.");
      seen.add(child.id);
      all.push(child);
      parents.push(child.id);
    }
  }
  return all;
}

const projectDelete = defineOp({
  name: "project.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete an empty project, move content to target, or delete content and subprojects. Preview with dryRun.",
  kind: "destructive",
  positional: ["slug"],
  input: z.strictObject({
    slug: projectRef,
    content: z
      .enum(["move", "delete"])
      .optional()
      .describe(
        "Move content and reparent subprojects, or delete the entire tree.",
      ),
    target: projectRef
      .optional()
      .describe("Active destination project for content=move."),
    dryRun,
  }),
  async handler(ctx, input) {
    human(ctx);
    const root = await getProject(ctx, input.slug);
    const children = await ctx.db.query.project.findMany({
      where: eq(s.project.parentId, root.id),
    });
    if (input.content === "move" && !input.target)
      validation("Pass target when content is move.");
    if (input.content !== "move" && input.target)
      validation("Pass target only when content is move.");
    const target = input.target
      ? await getProject(ctx, input.target)
      : undefined;
    if (
      target &&
      (target.archivedAt ||
        target.id === root.id ||
        children.some(({ id }) => id === target.id) ||
        (children.length && target.parentId))
    )
      validation(
        "Choose an active project outside this subtree. A destination for subprojects must be top-level.",
      );
    const tree = input.content === "move" ? [root] : [root, ...children];
    const projectIds = ids(tree);
    const portfolio = await projectDependencies(
      ctx,
      projectIds,
      tree.map(({ slug }) => `project:${slug}`),
    );
    const [tasks, docs, sources, timeline] = await Promise.all([
      ctx.db.query.task.findMany({
        where: inArray(s.task.projectId, projectIds),
      }),
      ctx.db.query.doc.findMany({
        where: inArray(s.doc.projectId, projectIds),
      }),
      // A meeting's source goes only with the meeting (meeting.delete); a
      // project move or delete re-files it with its meeting.
      ctx.db.query.source.findMany({
        where: and(
          inArray(s.source.projectId, projectIds),
          sql`${s.source.meta}->>'meetingId' is null`,
        ),
      }),
      ctx.db.query.timelineEntry.findMany({
        where: inArray(s.timelineEntry.projectId, projectIds),
      }),
    ]);
    const time = await ctx.db.query.timeEntry.findMany({
      where: or(
        inArray(s.timeEntry.projectId, projectIds),
        inArray(s.timeEntry.taskId, ids(tasks)),
      ),
    });
    if (
      time.length ||
      tree.some(({ hourlyRateCents }) => hourlyRateCents !== null)
    )
      owner(ctx);
    const archive: NextCall = {
      op: "project.archive",
      input: { slug: root.slug },
    };
    const destinations = await ctx.db.query.project.findMany({
      where: and(
        isNull(s.project.archivedAt),
        children.length ? isNull(s.project.parentId) : undefined,
      ),
      orderBy: s.project.slug,
    });
    const alternative = destinations.find(
      ({ id }) => id !== root.id && !children.some((c) => c.id === id),
    );
    const move: NextCall[] = alternative
      ? [
          {
            op: "project.delete",
            input: {
              slug: root.slug,
              target: alternative.slug,
              content: "move",
              dryRun: true,
            },
          },
        ]
      : [];
    const deps = await taskDependencies(ctx, tasks, ids(sources));
    const templateRefs = deps.templates.flatMap((week) =>
      week.templateRows
        .filter(
          ({ projectId, taskId }) =>
            (projectId && projectIds.includes(projectId)) ||
            (taskId && tasks.some(({ id }) => id === taskId)),
        )
        .map(() => week.id),
    );
    const blockers = [
      counted("subprojects", children.map(slugLabel)),
      counted("tasks", tasks.map(taskLabel)),
      counted("documents", docs.map(slugLabel)),
      counted("sources", ids(sources)),
      counted("timeline entries", ids(timeline)),
      counted("time entries", ids(time)),
      counted("timesheet template rows", templateRefs),
      ...(await projectDependencyCounts(ctx, portfolio)),
    ].filter(({ count }) => count > 0);
    if (!input.content && blockers.length)
      blocked("Choose what to do with the project's content.", blockers, [
        ...move,
        {
          op: "project.delete",
          input: { slug: root.slug, content: "delete", dryRun: true },
        },
        archive,
      ]);
    checkRuns(deps.runs);
    const plan = new Deletion(ctx, root.id, input.dryRun);
    await planProjectReferences(ctx, plan, tree, portfolio, target);
    if (target) {
      // Preserve approved and invoiced values. Changing the billing client requires reopening first.
      await protectTime(
        ctx,
        time.filter(
          (entry) =>
            entry.projectId === root.id &&
            (root.clientId !== target.clientId ||
              Boolean(
                entry.taskId && !tasks.some(({ id }) => id === entry.taskId),
              )),
        ),
        [archive],
      );
      projectMovePlan(ctx, plan, root, target, {
        children,
        tasks,
        docs,
        sources,
        timeline,
        time,
        deps,
      });
    } else {
      await protectTime(ctx, time, [...move, archive]);
      checkSources(sources);
      const sourceTasks = await ctx.db.query.task.findMany({
        where: inArray(s.task.sourceId, ids(sources)),
      });
      const keepTasks = sourceTasks.filter(
        (task) => !tasks.some(({ id }) => id === task.id),
      );
      plan.add(
        "moved",
        "tasks detached from source",
        keepTasks.map(taskLabel),
        async () => {
          for (const task of keepTasks)
            await ctx.audit.update("task", task, { sourceId: null });
        },
      );
      const affectedTimeline = [
        ...new Map(
          [...timeline, ...deps.timeline].map((row) => [row.id, row]),
        ).values(),
      ];
      plan.remove("time_entry", time);
      templatePlan(ctx, plan, deps.templates, ids(tasks), projectIds);
      await taskGraphPlan(
        ctx,
        plan,
        tasks,
        {
          ...deps,
          routineRuns: deps.routineRuns.filter(
            (run) => !portfolio.routines.some(({ id }) => id === run.routineId),
          ),
        },
        affectedTimeline,
      );
      await docsPlan(ctx, plan, docs);
      await planSourceReferences(
        ctx,
        plan,
        ids(sources),
        ids(portfolio.suggestions),
      );
      plan.remove("source", sources);
      plan.add(
        "kept",
        "source attachments",
        sources.flatMap(({ voiceFileId }) => voiceFileId ?? []),
      );
      plan.remove("project", children, slugLabel);
    }
    plan.remove("project", [root], slugLabel);
    return plan.finish(`Deleted project ${root.slug}.`, {
      entity: "project",
      id: root.id,
    });
  },
});

function projectMovePlan(
  ctx: RunContext,
  plan: Deletion,
  root: Project,
  target: Project,
  {
    children,
    tasks,
    docs,
    sources,
    timeline,
    time,
    deps,
  }: {
    children: Project[];
    tasks: Task[];
    docs: Doc[];
    sources: (typeof s.source.$inferSelect)[];
    timeline: (typeof s.timelineEntry.$inferSelect)[];
    time: (typeof s.timeEntry.$inferSelect)[];
    deps: Awaited<ReturnType<typeof taskDependencies>>;
  },
) {
  const taskIds = new Set(ids(tasks));
  const movedTime = time.filter((row) => row.projectId === root.id);
  plan.add(
    "kept",
    "time entries outside this project",
    ids(time.filter(({ projectId }) => projectId !== root.id)),
  );
  plan.add("moved", "time_entry", ids(movedTime), async () => {
    for (const entry of movedTime)
      await ctx.audit.update("time_entry", entry, {
        projectId: target.id,
        taskId: entry.taskId && taskIds.has(entry.taskId) ? entry.taskId : null,
      });
  });
  plan.add("moved", "project", children.map(slugLabel), async () => {
    for (const child of children)
      await ctx.audit.update("project", child, { parentId: target.id });
  });
  plan.add("moved", "task", tasks.map(taskLabel), async () => {
    for (const task of tasks)
      await ctx.audit.update("task", task, {
        projectId: target.id,
        side: target.tier === "produkt" ? (task.side ?? "produkt") : null,
        updatedAt: stamp(ctx),
      });
  });
  plan.add("moved", "doc", docs.map(slugLabel), async () => {
    for (const doc of docs)
      await ctx.audit.update("doc", doc, { projectId: target.id });
  });
  plan.add("moved", "source", ids(sources), async () => {
    for (const source of sources)
      await ctx.audit.update("source", source, { projectId: target.id });
  });
  plan.add("moved", "timeline", ids(timeline), async () => {
    for (const entry of timeline)
      await ctx.audit.update("timeline", entry, { projectId: target.id });
  });
  for (const [kind, refs] of [
    ["comments", ids(deps.comments)],
    ["task links", ids(deps.links)],
    ["runs", ids(deps.runs)],
    ["inbox items", ids(deps.inbox)],
  ] as const)
    plan.add("kept", kind, refs);
  templatePlan(ctx, plan, deps.templates, [...taskIds], [root.id], target.id);
}

const taskDelete = defineOp({
  name: "task.delete",
  summary: "Delete a trashed task or own agent draft. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({
    id: taskRef,
    time: z
      .enum(["detach", "delete"])
      .optional()
      .describe(
        "Keep linked time under its project or delete editable time with the task.",
      ),
    dryRun,
  }),
  async handler(ctx, input) {
    const task = await getTask(ctx, input.id);
    const deps = await taskDependencies(ctx, [task]);
    if (ctx.actor.kind === "agent") {
      if (
        task.creatorId !== ctx.actor.id ||
        task.status !== "draft" ||
        deps.requests.length > 0 ||
        deps.comments.some(
          ({ authorId, resolvedBy }) =>
            authorId !== ctx.actor.id ||
            (resolvedBy && resolvedBy !== ctx.actor.id),
        ) ||
        deps.links.some(({ createdBy }) => createdBy !== ctx.actor.id) ||
        deps.timeline.some(({ actorId }) => actorId !== ctx.actor.id)
      )
        forbidden(
          "Agents may delete only their own drafts without others' contributions.",
        );
    } else if (task.status !== "trash") {
      blocked(
        "Move the task to the trash first.",
        [counted("tasks", [taskLabel(task)])],
        [
          {
            op: task.status === "draft" ? "task.reject" : "task.status",
            input: {
              id: taskLabel(task),
              ...(task.status === "draft" ? {} : { status: "trash" }),
            },
          },
        ],
      );
    }
    checkRuns(deps.runs);
    const time = await ctx.db.query.timeEntry.findMany({
      where: eq(s.timeEntry.taskId, task.id),
    });
    if (time.length && ctx.actor.kind === "agent")
      forbidden("Ask a human to remove a draft linked to logged time.");
    if (time.length && !input.time)
      blocked(
        "Choose what to do with the task's time.",
        [counted("time entries", ids(time))],
        [
          {
            op: "task.delete",
            input: { id: taskLabel(task), time: "detach", dryRun: true },
          },
          {
            op: "task.delete",
            input: { id: taskLabel(task), time: "delete", dryRun: true },
          },
        ],
      );
    if (time.some(({ actorId }) => actorId !== ctx.actor.id)) owner(ctx);
    await protectTime(ctx, time, [
      {
        op: "task.restore",
        input: {
          id: taskLabel(task),
          reason: "Keep the task linked to protected time.",
        },
      },
    ]);
    const plan = new Deletion(ctx, task.id, input.dryRun);
    if (input.time === "detach")
      plan.add("moved", "time_entry", ids(time), async () => {
        for (const entry of time)
          await ctx.audit.update("time_entry", entry, { taskId: null });
      });
    else plan.remove("time_entry", time);
    templatePlan(ctx, plan, deps.templates, [task.id], []);
    await taskGraphPlan(ctx, plan, [task], deps, deps.timeline);
    return plan.finish(`Deleted task ${taskLabel(task)}.`, {
      entity: "task",
      id: task.id,
    });
  },
});

const docDelete = defineOp({
  name: "doc.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete an archived wiki document and its versions. For collections pass children=true to delete the subtree. Preview with dryRun.",
  kind: "destructive",
  positional: ["slug"],
  input: z.strictObject({
    slug,
    children: z
      .boolean()
      .optional()
      .describe("Explicitly delete all descendants."),
    dryRun,
  }),
  async handler(ctx, input) {
    human(ctx);
    const root = await getDoc(ctx, input.slug);
    if (!root.archivedAt)
      blocked(
        "Archive the document before deleting it.",
        [counted("documents", [root.slug])],
        [{ op: "doc.archive", input: { slug: root.slug } }],
      );
    const docs = await descendantDocs(ctx, root);
    if (docs.length > 1 && !input.children)
      blocked(
        "The document has descendants.",
        [counted("child documents", docs.slice(1).map(slugLabel))],
        [
          {
            op: "doc.delete",
            input: { slug: root.slug, children: true, dryRun: true },
          },
          ...docs
            .filter(({ parentId }) => parentId === root.id)
            .slice(0, 5)
            .map(({ slug }) => ({
              op: "doc.move",
              input: { slug, parent: null },
            })),
        ],
      );
    const plan = new Deletion(ctx, root.id, input.dryRun);
    await docsPlan(ctx, plan, docs);
    return plan.finish(`Deleted wiki document ${root.slug}.`, {
      entity: "doc",
      id: root.id,
    });
  },
});

const clientDelete = defineOp({
  name: "client.delete",
  mcp: "code-only",
  summary:
    "Owner only. Delete a client. Pass detachProjects=true to keep its projects without a client. Preview with dryRun.",
  kind: "destructive",
  positional: ["client"],
  input: z.strictObject({
    client: clientRef,
    detachProjects: z
      .boolean()
      .optional()
      .describe("Clear this client on its projects."),
    dryRun,
  }),
  async handler(ctx, input) {
    owner(ctx);
    const client = await getClient(ctx, input.client);
    const projects = await ctx.db.query.project.findMany({
      where: eq(s.project.clientId, client.id),
    });
    const archive = { op: "client.archive", input: { client: client.id } };
    const portfolio = await projectDependencies(
      ctx,
      ids(projects),
      projects.map(({ slug }) => `project:${slug}`),
    );
    if (projects.length && !input.detachProjects)
      blocked(
        "This client is still assigned to projects.",
        [counted("projects", projects.map(slugLabel))],
        [
          {
            op: "client.delete",
            input: { client: client.id, detachProjects: true, dryRun: true },
          },
          archive,
        ],
      );
    const time = await ctx.db.query.timeEntry.findMany({
      where: inArray(s.timeEntry.projectId, ids(projects)),
    });
    await protectTime(ctx, time, [archive]);
    const plan = new Deletion(ctx, client.id, input.dryRun);
    plan.add(
      "moved",
      "projects detached",
      projects.map(slugLabel),
      async () => {
        for (const project of projects)
          await ctx.audit.update("project", project, { clientId: null });
      },
    );
    plan.add("kept", "time_entry", ids(time));
    for (const group of await projectDependencyCounts(ctx, portfolio))
      plan.include("kept", group);
    plan.remove("client", [client], ({ name }) => name);
    return plan.finish(`Deleted client ${client.name}.`, {
      entity: "client",
      id: client.id,
    });
  },
});

const commentDelete = defineOp({
  name: "comment.delete",
  summary: "Delete your comment, or any as owner. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, input) {
    const comment = found(
      await ctx.db.query.comment.findFirst({
        where: eq(s.comment.id, input.id),
      }),
      "Comment",
    );
    if (ctx.actor.id !== comment.authorId) owner(ctx);
    if (ctx.actor.kind === "agent" && comment.resolvedAt)
      forbidden("Only humans can delete a resolved comment.");
    const plan = new Deletion(ctx, comment.id, input.dryRun);
    plan.remove(
      "inbox_item",
      await ctx.db.query.inboxItem.findMany({
        where: eq(s.inboxItem.commentId, comment.id),
      }),
    );
    plan.remove("comment", [comment]);
    return plan.finish("Deleted comment.", {
      entity: "comment",
      id: comment.id,
    });
  },
});

const sourceDelete = defineOp({
  name: "source.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete a source and its timeline entries. Pass detachTasks=true to retain linked tasks. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({
    id: recordId,
    detachTasks: z
      .boolean()
      .optional()
      .describe("Keep tasks and detach this source."),
    dryRun,
  }),
  async handler(ctx, input) {
    human(ctx);
    const source = found(
      await ctx.db.query.source.findFirst({
        where: and(
          eq(s.source.id, input.id),
          sourceVisible(ctx.actor.ownerId ?? ctx.actor.id),
        ),
      }),
      "Source",
    );
    if (typeof source.meta?.meetingId === "string")
      conflict(
        "Diese Quelle gehört zu einem Meeting: lösche das Meeting.",
        "Use meeting.delete.",
      );
    checkSources([source]);
    const tasks = await ctx.db.query.task.findMany({
      where: eq(s.task.sourceId, source.id),
    });
    if (tasks.length && !input.detachTasks)
      blocked(
        "Tasks still reference this source.",
        [counted("tasks", tasks.map(taskLabel))],
        [
          {
            op: "source.delete",
            input: { id: source.id, detachTasks: true, dryRun: true },
          },
        ],
      );
    const plan = new Deletion(ctx, source.id, input.dryRun);
    plan.add(
      "moved",
      "tasks detached from source",
      tasks.map(taskLabel),
      async () => {
        for (const task of tasks)
          await ctx.audit.update("task", task, { sourceId: null });
      },
    );
    plan.remove(
      "timeline",
      await ctx.db.query.timelineEntry.findMany({
        where: eq(s.timelineEntry.sourceId, source.id),
      }),
    );
    plan.add(
      "kept",
      "attachment",
      source.voiceFileId ? [source.voiceFileId] : [],
    );
    await planSourceReferences(ctx, plan, [source.id]);
    plan.remove("source", [source]);
    return plan.finish("Deleted source.", { entity: "source", id: source.id });
  },
});

const fileDelete = defineOp({
  name: "file.delete",
  mcp: "code-only",
  summary:
    "Human only. Remove an unused attachment you uploaded, or any unused attachment as owner. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, input) {
    human(ctx);
    const file = await getFile(ctx, input.id);
    if (file.createdBy !== ctx.actor.id || file.ownerOnly) owner(ctx);
    const path = `/api/v1/files/${file.id}`;
    const [memos, docs, tasks, comments, timeline, evidence] =
      await Promise.all([
        ctx.db.query.source.findMany({
          where: eq(s.source.voiceFileId, file.id),
        }),
        ctx.db.query.doc.findMany({
          where: sql`strpos(${s.doc.bodyMd}, ${path}) > 0`,
        }),
        ctx.db.query.task.findMany({
          where: sql`strpos(${s.task.body}, ${path}) > 0`,
        }),
        ctx.db.query.comment.findMany({
          where: sql`strpos(${s.comment.body}, ${path}) > 0`,
        }),
        ctx.db.query.timelineEntry.findMany({
          where: sql`strpos(${s.timelineEntry.body}, ${path}) > 0`,
        }),
        ctx.db.query.evidence.findMany({
          where: eq(s.evidence.fileId, file.id),
        }),
      ]);
    const blockers = [
      counted("sources", ids(memos)),
      counted("evidence", ids(evidence)),
      counted("documents", docs.map(slugLabel)),
      counted("tasks", tasks.map(taskLabel)),
      counted("comments", ids(comments)),
      counted("timeline entries", ids(timeline)),
    ].filter(({ count }) => count);
    if (blockers.length)
      blocked("Remove the attachment references first.", blockers, [
        ...evidence.slice(0, 3).map(({ id }) => ({
          op: "evidence.remove",
          input: { id, dryRun: true },
        })),
        ...memos.slice(0, 3).map(({ id }) => ({
          op: "source.delete",
          input: { id, detachTasks: true, dryRun: true },
        })),
        ...docs
          .slice(0, 3)
          .map(({ slug }) => ({ op: "doc.get", input: { slug } })),
        ...tasks
          .slice(0, 3)
          .map((task) => ({ op: "task.get", input: { id: taskLabel(task) } })),
        ...comments.slice(0, 3).map(({ id }) => ({
          op: "comment.delete",
          input: { id, dryRun: true },
        })),
        ...timeline.slice(0, 3).map(({ id }) => ({
          op: "timeline.remove",
          input: { id, dryRun: true },
        })),
      ]);
    const plan = new Deletion(ctx, file.id, input.dryRun);
    plan.add("deleted", "file", [file.name], () =>
      ctx.audit.update("file", file, { deletedAt: stamp(ctx) }),
    );
    return plan.finish(`Deleted attachment ${file.name}.`);
  },
});

const tagDelete = defineOp({
  name: "tag.delete",
  mcp: "code-only",
  summary:
    "Human only. Remove an exact tag from tasks, time entries, ideas and Asse entries. Protected time blocks the change. Preview with dryRun.",
  kind: "destructive",
  positional: ["tag"],
  input: z.strictObject({ tag: z.string().min(1).max(120), dryRun }),
  async handler(ctx, { tag, dryRun }) {
    human(ctx);
    const areas = await readAreas(ctx.db);
    const [tasks, time, ideas, assets] = await Promise.all([
      ctx.db.query.task.findMany({ where: sql`${tag} = any(${s.task.tags})` }),
      areas.time
        ? ctx.db.query.timeEntry.findMany({
            where: sql`${tag} = any(${s.timeEntry.tags})`,
          })
        : [],
      areas.ideas
        ? ctx.db.query.idea.findMany({
            where: sql`${tag} = any(${s.idea.tags})`,
          })
        : [],
      areas.asse
        ? ctx.db.query.asset.findMany({
            where: sql`${tag} = any(${s.asset.tags})`,
          })
        : [],
    ]);
    if (time.length) owner(ctx);
    await protectTime(ctx, time);
    const plan = new Deletion(ctx, tag, dryRun);
    plan.add("deleted", "task tags", tasks.map(taskLabel), async () => {
      for (const task of tasks)
        await ctx.audit.update("task", task, {
          tags: task.tags.filter((value) => value !== tag),
        });
    });
    plan.add("deleted", "time entry tags", ids(time), async () => {
      for (const entry of time)
        await ctx.audit.update("time_entry", entry, {
          tags: entry.tags.filter((value) => value !== tag),
        });
    });
    plan.add(
      "deleted",
      "idea tags",
      ideas.map(({ num }) => `I-${num}`),
      async () => {
        for (const idea of ideas)
          await ctx.audit.update("idea", idea, {
            tags: idea.tags.filter((value) => value !== tag),
          });
      },
    );
    plan.add(
      "deleted",
      "asset tags",
      assets.map(({ title }) => title),
      async () => {
        for (const asset of assets)
          await ctx.audit.update("asset", asset, {
            tags: asset.tags.filter((value) => value !== tag),
          });
      },
    );
    return plan.finish(`Deleted tag ${tag}.`);
  },
});

const runDelete = defineOp({
  name: "run.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete a finished execution record. Cancel a running lease first. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, input) {
    human(ctx);
    const run = found(
      await ctx.db.query.agentRun.findFirst({
        where: eq(s.agentRun.id, input.id),
      }),
      "Run",
    );
    checkRuns([run]);
    const plan = new Deletion(ctx, run.id, input.dryRun);
    const requests = await ctx.db.query.request.findMany({
      where: or(
        eq(s.request.runId, run.id),
        eq(s.request.recoveryRunId, run.id),
      ),
    });
    plan.add("moved", "requests detached from run", ids(requests), async () => {
      for (const row of requests)
        await ctx.audit.update(
          "request",
          row,
          {
            runId: null,
            ...(row.recoveryRunId === run.id
              ? {
                  recoveryRunId: null,
                  closedAt: ctx.now.toISOString(),
                  answeredAt: ctx.now.toISOString(),
                }
              : {}),
          },
          true,
        );
    });
    plan.remove("agent_run", [run]);
    return plan.finish("Deleted completed run.");
  },
});

export const deleteContentOps = [
  projectDelete,
  taskDelete,
  docDelete,
  clientDelete,
  commentDelete,
  sourceDelete,
  fileDelete,
  tagDelete,
  runDelete,
] as const;
