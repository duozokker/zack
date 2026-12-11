import type { Zack } from "../../../../packages/client/src/api";

declare const app: Zack;
const { list: renamed } = app.task;
void renamed({});
