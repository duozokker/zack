import type { ComponentType, ReactNode } from "react";
import type { PlainKey } from "../i18n";
import type { Status, TaskFilter } from "../tasks/model";
import { BoardView, openBoardStatuses } from "./BoardView";
import { GraphView } from "./GraphView";
import { ListView } from "./ListView";
import { TableView } from "./TableView";

/** What every view of /alle gets: the filters from the URL as a `task.list` input. */
export type ViewProps = {
  filter: TaskFilter;
  empty: ReactNode;
  emptyHint?: ReactNode;
};

export type ViewDef = {
  id: string;
  label: PlainKey;
  component: ComponentType<ViewProps>;
  /** The view shows statuses itself (board columns): hide the status filter. */
  ownsStatus?: boolean;
  /** The only statuses the view shows; the page count counts just these. */
  statuses?: readonly Status[];
};

/**
 * The views of /alle, in switcher order. The first is the default.
 */
export const views = [
  { id: "list", label: "webViews.viewList", component: ListView },
  {
    id: "board",
    label: "webViews.viewBoard",
    component: BoardView,
    ownsStatus: true,
    statuses: openBoardStatuses,
  },
  { id: "table", label: "webViews.viewTable", component: TableView },
  {
    id: "graph",
    label: "webViews.viewGraph",
    component: GraphView,
    ownsStatus: true,
  },
] as const satisfies readonly ViewDef[];

export const viewById = (id: unknown): ViewDef =>
  views.find((view) => view.id === id) ?? views[0];
