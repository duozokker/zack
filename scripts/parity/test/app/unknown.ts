import { opWithEvents } from "./lib/api";
export function unsafeName(name: string) {
  return opWithEvents(name, {});
}
