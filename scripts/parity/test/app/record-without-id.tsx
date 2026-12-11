import { CommandItem } from "cmdk";

type Entry = { id: string; label: string };
const base = { label: "Ohne eigene Identität" };
const entries: Entry[] = [{ ...base, id: "x" }];
export const list = entries.map((entry) => (
  <CommandItem key={entry.id} value={entry.id} />
));
