import {
  defaultAreaIds,
  namespaceArea,
  placeArea,
} from "../../packages/core/src/area-definitions.ts";

const commands = {
  "Timer starten": "time",
  "Timer stoppen": "time",
  "Timer wechseln": "time",
  "Zeit nachtragen": "time",
  "Idee festhalten": "ideas",
  "Erfolg festhalten": "asse",
  "find asset": "asse",
  "find win": "asse",
};

export function parityArea(identity) {
  const split = identity.indexOf(" ");
  const kind = identity.slice(0, split);
  const name = identity.slice(split + 1);
  if (kind === "operation") return namespaceArea(name);
  if (kind === "route" || (kind === "command" && name.startsWith("go "))) {
    const path = kind === "route" ? name : name.slice(3);
    return placeArea(path);
  }
  if (kind === "command") return commands[name];
  if (kind === "navigation" || kind === "shortcut") {
    const action = name.split(" @ ")[0];
    const prefix = action.split(".")[0];
    return prefix === "nav"
      ? placeArea(`/${action.split(".")[1]}`)
      : {
          idea: "ideas",
          time: "time",
          asset: "asse",
          win: "asse",
          wiki: "wiki",
        }[prefix];
  }
}

export function optionalParity(identity) {
  const area = parityArea(identity);
  return !!area && area !== "core" && !defaultAreaIds.includes(area);
}
