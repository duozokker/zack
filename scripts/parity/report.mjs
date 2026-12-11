import { compare } from "./compare.mjs";

const { rows, errors } = compare();
console.table(rows);
if (errors.length) {
  console.error(errors.join("\n"));
  process.exitCode = 1;
}
