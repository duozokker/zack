import "@xyflow/react/dist/base.css";
import "./graph.css";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  BaseEdge,
  type Connection,
  type Edge,
  EdgeLabelRenderer,
  type EdgeProps,
  getBezierPath,
  Handle,
  MarkerType,
  type Node,
  type NodeProps,
  Panel,
  Position,
  ReactFlow,
  useEdgesState,
  useNodesInitialized,
  useNodesState,
  useReactFlow,
} from "@xyflow/react";
import type { OpOutput } from "@zack/core";
import { memo, useCallback, useEffect, useMemo, useState } from "react";
import { useUndo } from "../history/undo";
import { useT } from "../i18n";
import { errorText, op, opKey } from "../lib/api";
import { openTasksQuery } from "../projects/data";
import { useActors, useMe } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { type Actor, type TaskCard, taskId } from "../tasks/model";
import { Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { IconClose, IconPlus } from "../ui/icons";
import { ringState, StateRing } from "../ui/StateRing";
import { toast } from "../ui/Toast";
import { layoutGraph, NODE_W } from "./layout";
import { graphFrame } from "./TaskGraph";

type Link = OpOutput<"task.links">[number];
type Kind = Link["kind"];
type TaskData = { num: number; task?: TaskCard; assignee?: Actor; me: boolean };
type TaskNode = Node<TaskData, "task">;
type LinkEdge = Edge<{ kind: Kind; onRemove: (id: string) => void }, "link">;

const kindLabel = {
  blocks: "webGraph.blocks",
  relates: "webGraph.linked",
} as const satisfies Record<Kind, string>;

const TaskNodeView = memo(function TaskNodeView({
  data,
  selected,
}: NodeProps<TaskNode>) {
  const t = useT();
  const { task, num, assignee, me } = data;
  const draft = task?.status === "draft";
  return (
    <div
      className={cx(
        "group relative rounded-[14px] bg-[linear-gradient(180deg,#1c2242,#12162c)] px-3 py-2.5 transition-[box-shadow,filter] duration-150 hover-fine:brightness-110",
        draft
          ? "border border-dashed border-contrast/35"
          : "shadow-[inset_0_1px_0_rgb(255_255_255/0.14),inset_0_0_0_1px_rgb(255_255_255/0.07),0_12px_26px_-14px_rgb(0_0_10/0.9)]",
        selected &&
          "shadow-[inset_0_1px_0_rgb(255_255_255/0.2),0_0_0_1.5px_var(--color-strom),0_0_24px_rgb(111_157_255/0.35)]",
      )}
      style={{ width: NODE_W }}
    >
      <div className={cx("flex flex-col gap-2", draft && "opacity-[0.85]")}>
        {task?.blocker ? (
          <span
            aria-hidden="true"
            className="edge-bernstein absolute top-2.5 bottom-2.5 left-0 w-[3px] rounded-full"
          />
        ) : null}
        <div className="flex min-w-0 items-start gap-2">
          <StateRing
            size={15}
            state={task ? ringState(task) : "open"}
            className="mt-[2px]"
          />
          <p className="line-clamp-2 min-h-9 text-meta font-medium text-text">
            {task?.title ?? t("webGraph.nichtGeladen")}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <span className="shrink-0 font-mono whitespace-nowrap text-[11px] text-text-3">
            {taskId(num)}
          </span>
          {task?.blocker && (
            <span className="min-w-0 truncate text-[11px] text-warn">
              {task.blocker}
            </span>
          )}
          <span className="ml-auto">
            {assignee ? (
              <Avatar actor={assignee} size="xs" me={me} />
            ) : (
              <span
                className="block size-5 rounded-full border border-dashed border-text-3/60"
                title={t("webGraph.niemandZugewiesen")}
              />
            )}
          </span>
        </div>
      </div>
      <Handle type="target" position={Position.Left} />
      <Handle type="source" position={Position.Right} />
    </div>
  );
});

function LinkEdgeView({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  markerEnd,
  selected,
  data,
}: EdgeProps<LinkEdge>) {
  const t = useT();
  const [path, labelX, labelY] = getBezierPath({
    sourceX,
    sourceY,
    targetX,
    targetY,
    sourcePosition,
    targetPosition,
  });
  const blocks = data?.kind === "blocks";
  return (
    <>
      <BaseEdge
        id={id}
        path={path}
        markerEnd={markerEnd}
        interactionWidth={18}
        style={{
          stroke: blocks
            ? "rgb(255 196 90 / 0.7)"
            : selected
              ? "rgb(111 157 255 / 0.95)"
              : "rgb(170 195 255 / 0.34)",
          strokeWidth: selected ? 1.5 : 1,
        }}
      />
      <EdgeLabelRenderer>
        <div
          className="nodrag nopan pointer-events-auto absolute flex items-center gap-1"
          style={{
            transform: `translate(-50%, -50%) translate(${labelX}px, ${labelY}px)`,
          }}
        >
          <span
            className={cx(
              "rounded-full border bg-deep px-2 py-px text-[11px] leading-4 font-medium",
              blocks
                ? "border-bernstein/45 text-bernstein"
                : "border-line-strong text-text-2",
              selected && "border-strom",
            )}
          >
            {data ? t(kindLabel[data.kind]) : ""}
          </span>
          {selected && data && (
            <button
              type="button"
              aria-label={t("webGraph.verknuepfungEntfernen")}
              onClick={() => data.onRemove(id)}
              className="press flex size-5 items-center justify-center rounded-full border border-line-strong bg-raised text-text-2 outline-none hover-fine:text-danger focus-visible:outline-solid"
            >
              <IconClose size={10} />
            </button>
          )}
        </div>
      </EdgeLabelRenderer>
    </>
  );
}

const nodeTypes = { task: TaskNodeView };
const noTasks: TaskCard[] = [];
const edgeTypes = { link: LinkEdgeView };

function ZoomButtons() {
  const t = useT();
  const flow = useReactFlow();
  return (
    <Panel position="bottom-left" className="flex flex-col gap-1">
      <Button
        variant="secondary"
        size="sm"
        square
        aria-label={t("webGraph.vergroessern")}
        className="bg-raised"
        icon={<IconPlus size={14} />}
        onClick={() => void flow.zoomIn({ duration: 160 })}
      />
      <Button
        variant="secondary"
        size="sm"
        square
        aria-label={t("webGraph.verkleinern")}
        className="bg-raised"
        icon={
          <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
            <path
              d="M3.5 8h9"
              stroke="currentColor"
              strokeWidth="1.4"
              strokeLinecap="round"
            />
          </svg>
        }
        onClick={() => void flow.zoomOut({ duration: 160 })}
      />
    </Panel>
  );
}

/** Fits the view again whenever the set of nodes changes (data arrived). */
const READABLE_ZOOM = 0.7;

function FitOnChange({
  signature,
  readable,
}: {
  signature: string;
  /** On phones, keep text legible and let the user pan instead. */
  readable: boolean;
}) {
  const flow = useReactFlow();
  const ready = useNodesInitialized();
  useEffect(() => {
    if (!ready || !signature) return;
    void flow
      .fitView({
        padding: 0.15,
        maxZoom: 1.1,
        minZoom: readable ? READABLE_ZOOM : undefined,
      })
      .then(() => {
        // Too wide to fit legibly: start at the first column, not the middle.
        if (!readable || flow.getZoom() > READABLE_ZOOM) return;
        const bounds = flow.getNodesBounds(flow.getNodes());
        void flow.setViewport({
          x: 16 - bounds.x * READABLE_ZOOM,
          y: 16 - bounds.y * READABLE_ZOOM,
          zoom: READABLE_ZOOM,
        });
      });
  }, [ready, signature, flow, readable]);
  return null;
}

/** Whether this pointer can draw links (not on touch-only phones). */
function useFinePointer() {
  const [fine, setFine] = useState(true);
  useEffect(() => {
    const query = matchMedia("(pointer: fine)");
    setFine(query.matches);
    const update = () => setFine(query.matches);
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);
  return fine;
}

/**
 * The React Flow canvas: dagre layout once per data change, pan and zoom,
 * click opens the task, dragging from a node's edge to another links them.
 */
export default function GraphCanvas({
  project,
  links,
}: {
  project?: string;
  links: Link[];
}) {
  const t = useT();
  const { data: open = noTasks } = useQuery(openTasksQuery);
  const actors = useActors();
  const me = useMe();
  const client = useQueryClient();
  const openTask = useOpenTask();
  const offerUndo = useUndo();
  const editable = useFinePointer();
  const [newKind, setNewKind] = useState<Kind>("relates");

  const linksKey = useMemo(
    () => opKey("task.links", project ? { project } : {}),
    [project],
  );
  const refresh = useCallback(
    (nums: number[]) => {
      void client.invalidateQueries({ queryKey: opKey("task.links") });
      void client.invalidateQueries({ queryKey: opKey("history.list") });
      for (const id of nums)
        void client.invalidateQueries({ queryKey: opKey("task.get", { id }) });
    },
    [client],
  );
  /** Applies a change to the cached links, writes, rolls back on error. */
  const write = useCallback(
    async (
      change: (links: Link[]) => Link[],
      run: () => Promise<unknown>,
      nums: number[],
    ) => {
      await client.cancelQueries({ queryKey: linksKey });
      const before = client.getQueryData<Link[]>(linksKey);
      client.setQueryData<Link[]>(linksKey, (rows = []) => change(rows));
      try {
        await run();
        return true;
      } catch (error) {
        client.setQueryData(linksKey, before);
        toast.error(errorText(error));
        return false;
      } finally {
        refresh(nums);
      }
    },
    [client, refresh, linksKey],
  );

  const link = useCallback(
    (from: number, to: number, kind: Kind) =>
      write(
        (rows) => [...rows, { id: `temp-${from}-${to}`, from, to, kind }],
        () => op("task.link", { id: from, to, kind }),
        [from, to],
      ),
    [write],
  );
  const unlink = useCallback(
    (target: Link) =>
      write(
        (rows) =>
          rows.filter(
            (row) =>
              row.id !== target.id &&
              !(
                row.kind === target.kind &&
                [row.from, row.to].sort().join() ===
                  [target.from, target.to].sort().join()
              ),
          ),
        () =>
          op("task.unlink", {
            id: target.from,
            to: target.to,
            kind: target.kind,
          }),
        [target.from, target.to],
      ),
    [write],
  );

  const onRemove = useCallback(
    async (id: string) => {
      const target = links.find((l) => l.id === id);
      if (!target || !(await unlink(target))) return;
      offerUndo(
        t("webGraph.verknuepfungEntfernt", {
          taskId: taskId(target.from),
          taskId2: taskId(target.to),
        }),
        () => link(target.from, target.to, target.kind),
      );
    },
    [links, unlink, link, offerUndo, t],
  );
  const onConnect = useCallback(
    async ({ source, target }: Connection) => {
      const from = Number(source);
      const to = Number(target);
      if (!from || !to || from === to) return;
      if (!(await link(from, to, newKind))) return;
      // The server normalizes the direction of "relates", for unlink too.
      const label =
        newKind === "blocks"
          ? t("webGraph.blockedTask", { from: taskId(from), to: taskId(to) })
          : t("webGraph.linkedTasks", { from: taskId(from), to: taskId(to) });
      offerUndo(label, () => unlink({ id: "", from, to, kind: newKind }));
    },
    [link, unlink, newKind, offerUndo, t],
  );

  const computed = useMemo(() => {
    const byNum = new Map(open.map((t) => [t.num, t]));
    const linked = [...new Set(links.flatMap((l) => [l.from, l.to]))];
    const loose = project
      ? open
          .filter((t) => t.project === project && !linked.includes(t.num))
          .map((t) => t.num)
      : [];
    const positions = layoutGraph(
      linked.map(String),
      loose.map(String),
      links.map((l) => ({ source: String(l.from), target: String(l.to) })),
    );
    const nodes: TaskNode[] = [...linked, ...loose].map((num) => {
      const task = byNum.get(num);
      const assignee = task?.assignee
        ? actors.byHandle.get(task.assignee)
        : undefined;
      return {
        id: String(num),
        type: "task",
        position: positions.get(String(num)) ?? { x: 0, y: 0 },
        data: { num, task, assignee, me: assignee?.id === me.id },
      };
    });
    const edges: LinkEdge[] = links.map((l) => ({
      id: l.id,
      type: "link",
      source: String(l.from),
      target: String(l.to),
      data: { kind: l.kind, onRemove },
      markerEnd:
        l.kind === "blocks"
          ? {
              type: MarkerType.ArrowClosed,
              width: 14,
              height: 14,
              color: "rgb(245 184 74 / 0.7)",
            }
          : undefined,
    }));
    return { nodes, edges };
  }, [open, links, project, actors, me.id, onRemove]);

  const [nodes, setNodes, onNodesChange] = useNodesState<TaskNode>(
    computed.nodes,
  );
  const [edges, setEdges, onEdgesChange] = useEdgesState<LinkEdge>(
    computed.edges,
  );
  useEffect(() => setNodes(computed.nodes), [computed.nodes, setNodes]);
  useEffect(() => setEdges(computed.edges), [computed.edges, setEdges]);

  return (
    <div>
      {editable && (
        <div className="mb-3 flex flex-wrap items-center gap-x-4 gap-y-2">
          <fieldset className="flex h-[34px] items-center gap-1 rounded-full bg-fill-1 pr-[3px] pl-3.5 text-meta shadow-[inset_0_0_0_1px_var(--color-line)]">
            <legend className="sr-only">
              {t("webGraph.neueVerknuepfungen")}
            </legend>
            <span className="mr-1 text-text-2">
              {t("webGraph.neueVerknuepfung")}
            </span>
            {(["relates", "blocks"] as const).map((kind) => (
              <button
                key={kind}
                type="button"
                aria-pressed={newKind === kind}
                onClick={() => setNewKind(kind)}
                className={cx(
                  "press h-7 rounded-full px-3 font-medium outline-none transition-colors duration-150 focus-visible:outline-solid",
                  newKind === kind
                    ? kind === "blocks"
                      ? "bg-bernstein/18 text-bernstein"
                      : "bg-fill-3 text-text"
                    : "text-text-2 hover-fine:text-text",
                )}
              >
                {t(kindLabel[kind])}
              </button>
            ))}
          </fieldset>
          <span className="text-meta text-text-2">
            {t("webGraph.vomRandEinerAufgabe")}
          </span>
        </div>
      )}
      <div className={cx(graphFrame, "zack-graph")}>
        <ReactFlow<TaskNode, LinkEdge>
          nodes={nodes}
          edges={edges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          onNodesChange={onNodesChange}
          onEdgesChange={onEdgesChange}
          onConnect={editable ? onConnect : undefined}
          onNodeClick={(_event, node) => openTask(node.data.num)}
          onEdgesDelete={(deleted) => {
            for (const edge of deleted) void onRemove(edge.id);
          }}
          deleteKeyCode={editable ? ["Backspace", "Delete"] : null}
          nodesConnectable={editable}
          nodesDraggable={editable}
          minZoom={0.25}
          maxZoom={1.75}
          onlyRenderVisibleElements
          attributionPosition="bottom-right"
        >
          <ZoomButtons />
          <FitOnChange
            signature={computed.nodes.map((n) => n.id).join()}
            readable={!editable}
          />
        </ReactFlow>
      </div>
    </div>
  );
}
