import { Graph, layout } from "@dagrejs/dagre";

export const NODE_W = 224;
export const NODE_H = 76;
const GRID_GAP = 20;
const GRID_COLUMNS = 3;

/**
 * Positions linked nodes with dagre (left to right) and puts unlinked nodes
 * in a grid below them, so they stay reachable for new links.
 */
export function layoutGraph(
  linked: string[],
  loose: string[],
  edges: { source: string; target: string }[],
) {
  const positions = new Map<string, { x: number; y: number }>();
  let bottom = 0;
  if (linked.length) {
    const graph = new Graph();
    graph.setGraph({
      rankdir: "LR",
      nodesep: 28,
      ranksep: 88,
      marginx: 0,
      marginy: 0,
    });
    graph.setDefaultEdgeLabel(() => ({}));
    for (const id of linked)
      graph.setNode(id, { width: NODE_W, height: NODE_H });
    for (const edge of edges) graph.setEdge(edge.source, edge.target);
    layout(graph);
    for (const id of linked) {
      const node = graph.node(id);
      const position = { x: node.x - NODE_W / 2, y: node.y - NODE_H / 2 };
      positions.set(id, position);
      bottom = Math.max(bottom, position.y + NODE_H);
    }
  }
  const top = linked.length ? bottom + 64 : 0;
  loose.forEach((id, index) => {
    positions.set(id, {
      x: (index % GRID_COLUMNS) * (NODE_W + GRID_GAP),
      y: top + Math.floor(index / GRID_COLUMNS) * (NODE_H + GRID_GAP),
    });
  });
  return positions;
}
