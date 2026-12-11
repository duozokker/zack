import { opWithEvents as send } from "./lib/api";

type Action = "task.first" | "task.second";
function submit(renamed: Action) {
  return send(renamed, {});
}
submit("task.first");
