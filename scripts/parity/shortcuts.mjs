// Both sides write keys in tinykeys notation; this reads them alike for comparison.
export function key(s) {
  return s
    .toLowerCase()
    .replaceAll("[shift]+", "")
    .replaceAll("$mod", "mod")
    .replaceAll("umschalt", "shift")
    .replaceAll("arrowleft", "←")
    .replaceAll("arrowright", "→")
    .replaceAll("arrowup", "↑")
    .replaceAll("arrowdown", "↓")
    .replaceAll("escape", "esc")
    .replaceAll("−", "-");
}
