import { opWithEvents } from "../lib/api";
export function useIdeaMutations() {
  return { run: opWithEvents };
}
