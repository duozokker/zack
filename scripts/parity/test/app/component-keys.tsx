import type { KeyboardEvent } from "react";

function treeKey(event: KeyboardEvent) {
  if (event.key === "Home") return;
  if (event.key === "g") event.preventDefault();
}
export const tree = <button type="button" onKeyDown={treeKey} />;
