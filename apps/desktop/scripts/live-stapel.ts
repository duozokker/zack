// Database helpers for live-stapel.sh, against the dev server's own database (DATABASE_URL from
// the repository's .env). Only what the operations cannot do: clearing a test person's pile,
// moving the first go of drafts three hours back, and the day's wiki digest, which the server
// writes on its own schedule. Counting uses the server's own `waitingCards`.
//
//   bun --env-file=.env apps/desktop/scripts/live-stapel.ts clear <person-id>
//   bun --env-file=.env apps/desktop/scripts/live-stapel.ts shift <person-id>
//   bun --env-file=.env apps/desktop/scripts/live-stapel.ts digest <person-id>
//   bun apps/desktop/scripts/live-stapel.ts count < inbox-list.json
import postgres from "../../../packages/core/node_modules/postgres";
import { waitingCards } from "../../../packages/core/src/inbox-cards.ts";

const [command, person] = process.argv.slice(2);

if (command === "count") {
  // What the web header and `prime` count for the rows `inbox.list` gave the person.
  const rows = JSON.parse(await Bun.stdin.text()).data;
  const pile = waitingCards(rows);
  console.log(
    JSON.stringify({
      rows: rows.length,
      waiting: pile.length,
      cards: pile.map((card) => ({
        key: card.key,
        ids: card.rows.map((row) => row.id),
        kind: card.rows[0].kind,
        rows: card.rows.length,
        title: card.rows[0].title ?? null,
      })),
    }),
  );
  process.exit(0);
}

const sql = postgres(process.env.DATABASE_URL as string, { max: 1 });
try {
  if (command === "clear") {
    // Only the test person's pile, so the comparison starts from this pile alone.
    await sql`update inbox_item set cleared_at = now(), action = 'read'
      where actor_id = ${person} and cleared_at is null`;
    // Earlier runs' tasks go to the bin: the server folds a new task into an open one with
    // the same title, so leftovers would swallow this run's drafts.
    await sql`update task set status = 'trash', trashed_at = now()
      where assignee_id = ${person} and status <> 'trash' and creator_id in
        (select id from actor where kind = 'agent' and handle ~ '^(planer|messer|foto)-[0-9]+$')`;
  } else if (command === "shift") {
    // The first go three hours ago, a minute apart; the second go forty minutes ago.
    for (const [prefix, start] of [
      ["Workshop-Punkt ", 180],
      ["Angebotsdetail ", 40],
    ] as const) {
      const tasks = await sql`select id, title from task
        where title like ${`${prefix}%`} and status = 'draft' and assignee_id = ${person}
        order by title`;
      for (const task of tasks) {
        const n = Number(task.title.slice(prefix.length));
        const at = new Date(Date.now() - (start - n) * 60_000).toISOString();
        await sql`update task set created_at = ${at} where id = ${task.id}`;
        await sql`update inbox_item set created_at = ${at}
          where task_id = ${task.id} and actor_id = ${person}`;
      }
    }
  } else if (command === "digest") {
    const day = new Intl.DateTimeFormat("en-CA", {
      timeZone: "Europe/Berlin",
    }).format(new Date());
    const lines = [
      {
        id: "live:doc_suggestion",
        kind: "doc_suggestion",
        label: "Neuer Stand für „Workshop-Ablauf“ übernehmen?",
        ref: "workshop-ablauf",
        actionId: crypto.randomUUID(),
      },
      {
        id: "live:stale_doc",
        kind: "stale_doc",
        label: "Stimmt „Preisliste 2026“ noch?",
        ref: "preisliste-2026",
        actionId: "preisliste-2026",
      },
      {
        id: "live:dormant_project",
        kind: "dormant_project",
        label: "Lichtpunkt ruht seit drei Wochen. Aufwecken?",
        ref: "lichtpunkt",
        actionId: "lichtpunkt",
      },
    ];
    const [digest] = await sql`insert into memory_digest (actor_id, day_berlin, lines, summary_text)
      values (${person}, ${day}, ${sql.json(lines)}, ${"• Workshop-Ablauf\n• Preisliste 2026\n• Lichtpunkt"})
      on conflict (actor_id, day_berlin) do update set lines = excluded.lines
      returning id`;
    await sql`insert into inbox_item (actor_id, kind, memory_digest_id, title)
      values (${person}, 'memory_digest', ${digest.id}, 'Gedächtnis: 3 Punkte für dich')`;
  } else {
    throw new Error(`unknown command ${command}`);
  }
} finally {
  await sql.end();
}
