export type Selection = { anchor: number | null; ids: number[] };
export const emptySelection: Selection = { anchor: null, ids: [] };

export function selectTask(
  selection: Selection,
  order: readonly number[],
  id: number,
  gesture: "open" | "toggle" | "range" | "all",
): Selection {
  if (!order.includes(id)) return selection;
  if (gesture === "open") return { anchor: id, ids: [] };
  if (gesture === "all") return { anchor: id, ids: [...order] };
  if (gesture === "toggle") {
    const ids = new Set(selection.ids);
    if (!ids.delete(id)) ids.add(id);
    return { anchor: id, ids: order.filter((num) => ids.has(num)) };
  }
  const start = order.indexOf(selection.anchor ?? id);
  const end = order.indexOf(id);
  const from = start < 0 ? end : start;
  return {
    anchor: order[from],
    ids: order.slice(Math.min(from, end), Math.max(from, end) + 1),
  };
}
