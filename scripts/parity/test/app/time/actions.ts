import { opWithEvents } from "../lib/api";
export function useTimeWrite() {
  return { write: opWithEvents };
}
