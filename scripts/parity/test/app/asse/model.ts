import { opWithEvents } from "../lib/api";
export function usePortfolioWrite() {
  return { write: opWithEvents };
}
