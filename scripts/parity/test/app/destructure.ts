import { useTaskActions } from "./tasks/actions";

const actions = useTaskActions();
const { run: submit } = actions;
submit({ name: "task.delete", input: {} });
