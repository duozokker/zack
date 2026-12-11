import { TaskGraph } from "../graph/TaskGraph";
import type { ViewProps } from "./registry";

/** Links between open tasks. Only the project filter narrows the graph. */
export function GraphView({ filter }: ViewProps) {
  return <TaskGraph project={filter.project} />;
}
