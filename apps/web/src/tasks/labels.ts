import type { PlainKey } from "../i18n";
import type { Priority, Side, Status, Tier, Weight } from "./model";
import type { FieldKind } from "./pickers";

/**
 * The words for a task's fields as message keys: `t(weightKey[task.weight])`.
 * `model.ts` still has the same words in German as plain strings for the
 * areas that are not converted yet; those move here when their area does.
 */
export const statusKey: Record<Status, PlainKey> = {
  draft: "labels.statusDraft",
  backlog: "labels.statusBacklog",
  todo: "labels.statusTodo",
  doing: "labels.statusDoing",
  review: "labels.statusReview",
  done: "labels.statusDone",
  trash: "labels.statusTrash",
};
export const statusShortKey: Record<Status, PlainKey> = {
  ...statusKey,
  review: "webTasks.statusReviewShort",
};
export const weightKey: Record<Weight, PlainKey> = {
  big: "labels.weightBig",
  hard: "labels.weightHard",
  easy: "labels.weightEasy",
};
export const weightHintKey: Record<Weight, PlainKey> = {
  big: "labels.weightBigHint",
  hard: "labels.weightHardHint",
  easy: "labels.weightEasyHint",
};
export const weightFilterHintKey: Record<Weight, PlainKey> = {
  big: "webTasks.weightBigHintLegacy",
  hard: "labels.weightHardHint",
  easy: "labels.weightEasyHint",
};
export const priorityKey: Record<Priority, PlainKey> = {
  high: "labels.priorityHigh",
  mid: "labels.priorityMid",
  low: "labels.priorityLow",
};
export const sideKey: Record<Side, PlainKey> = {
  sales: "labels.sideSales",
  produkt: "labels.sideProduct",
};
export const tierKey: Record<Tier, PlainKey> = {
  firma: "labels.tierCompany",
  produkt: "labels.tierProducts",
  beratung: "labels.tierConsulting",
};
export const fieldKey: Record<FieldKind, PlainKey> = {
  assignee: "labels.fieldAssignee",
  project: "labels.fieldProject",
  side: "labels.fieldSide",
  weight: "labels.fieldWeight",
  priority: "labels.fieldPriority",
  plan: "labels.fieldPlan",
  due: "labels.fieldDue",
};
