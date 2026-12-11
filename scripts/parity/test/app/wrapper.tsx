import { CommandItem as Choice } from "cmdk";
export function Row({ value }: { value: string }) {
  return <Choice value={value} />;
}
const Renamed = Row;
export const entry = <Renamed value="review-command" />;
