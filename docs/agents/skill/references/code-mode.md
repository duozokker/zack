# Compose Zack operations with Code Mode

Use `search` on `/mcp/code` to look up operation signatures and submit a program to
`execute` as `{ "code": "..." }`. The snippets are async function bodies. Save one
as a file and run `zack run file.ts --json`, or pipe it to `zack run - --json`.
Set `dryRun: true` or pass `--dry-run` to preview the first planned write.
A program gets 10 seconds in total, 150 ms of its own CPU time, 64 operation calls
and 16 KiB of source; split larger batches into several runs.

## Raise the priority of up to twenty tasks

Use a reviewed tag so the operation only applies to the intended batch.

```ts code-mode
const tasks = await zack.task.list({ tag: "release-a", status: "todo", limit: 20 });
const changed: number[] = [];
for (const task of tasks) {
  await zack.task.update({ id: `Z-${task.num}`, priority: "high" });
  changed.push(task.num);
}
return changed;
```

## Publish weekly time totals

Set the dates and use an existing report page with one `Wochenstunden: offen` marker.
The operation keeps a wiki version.

```ts code-mode
const report = await zack.time.report({
  from: "2026-11-30",
  to: "2026-12-06",
  groupBy: "project",
});
const hours = (report.totals.seconds / 3600).toFixed(1);
await zack.doc.edit({
  slug: "wochenbericht",
  old: "Wochenstunden: offen",
  new: `Wochenstunden: ${hours}`,
});
return { hours };
```

## Patch a phrase across matching pages

Review the search scope first and keep the replacement specific.
Pass the version timestamp so a concurrent edit causes a conflict.

```ts code-mode
const matches = await zack.search({ query: "Pilotphase", limit: 10 });
const edited: string[] = [];
for (const hit of matches.docs) {
  const page = await zack.doc.get({ slug: hit.slug });
  const old = "Pilotphase ab Januar";
  if (page.bodyMd.split(old).length !== 2) continue;
  await zack.doc.update({
    slug: page.slug,
    expectedUpdatedAt: page.updatedAt,
    bodyMd: page.bodyMd.replace(old, "Pilotphase ab Februar"),
  });
  edited.push(page.slug);
}
return edited;
```

If a run fails, check `completed` and the named error before retrying. Use the
returned event IDs to inspect or revert completed writes through history.
