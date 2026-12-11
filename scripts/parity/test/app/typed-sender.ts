import { opQuery } from "./lib/api";

const send: (name: "task.delete", input: unknown) => unknown = opQuery;
send("task.delete", {});
