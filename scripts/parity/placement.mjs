// "Used somewhere, missing here": both apps call an operation, but the side named by an entry
// lacks it in the place its `where` names (the other side's place is named too). Such an
// identity is shared, so the plain inventory comparison cannot hold it; this check does.
// `placed[side]` maps an identity to every file that has it.
export function placementErrors(list, entries, placed) {
  const errors = [];
  for (const { side, items, where } of entries) {
    const other = side === "web" ? "desktop" : "web";
    if (!where?.[side] || !where?.[other])
      throw Error(
        `Parity placement entry in ${list} names where both sides keep it`,
      );
    for (const item of items) {
      const at = (s) =>
        [...(placed[s].get(item) ?? [])].filter((f) => f.startsWith(where[s]));
      if (!placed[side].has(item))
        errors.push(
          `${list}: ${side} has ${item} nowhere; record it as a plain gap, not a placement`,
        );
      else if (at(side).length)
        errors.push(
          `Remove stale placement from ${list}: ${side} ${item} is in ${at(side)[0]}`,
        );
      if (!at(other).length)
        errors.push(
          `${list}: ${other} does not have ${item} under ${where[other]}`,
        );
    }
  }
  return errors;
}
