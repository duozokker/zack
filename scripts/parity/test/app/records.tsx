import { CommandItem } from "cmdk";

type Entry = { id: string; label: string; group: string };
function Row({ value }: { entry: Entry; value: Entry["id"] }) {
  return <CommandItem value={value} />;
}
const entries: Entry[] = [{ id: "verb:done", label: "Erledigt", group: "a" }];
const push = (item: Omit<Entry, "group">) =>
  entries.push({ ...item, group: "b" });
push({ id: "verb:later", label: "Später" });
const recent = (n: number): Entry | null =>
  n ? { id: `task:${n}`, label: "hit", group: "c" } : null;
recent(1);
export const list = entries.map((entry) => (
  <Row key={entry.id} entry={entry} value={entry.id} />
));
