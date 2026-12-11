import { budget, measureDefaults } from "./simplicity-budget";

const measures = await measureDefaults();
console.log("| Measure | Now | Limit | Target | Distance |");
console.log("| --- | ---: | ---: | ---: | ---: |");
for (const name of new Set([
  ...Object.keys(budget),
  ...Object.keys(measures),
])) {
  const now = measures[name]?.now ?? 0;
  const rule = Object.hasOwn(budget, name) ? budget[name] : undefined;
  const distance = rule ? now - rule.target : undefined;
  console.log(
    `| ${name} | ${now} | ${rule?.limit ?? "—"} | ${rule?.target ?? "—"} | ${distance !== undefined && distance > 0 ? "+" : ""}${distance ?? "—"} |`,
  );
}
