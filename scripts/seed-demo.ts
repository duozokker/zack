/**
 * Fills a fresh dev database with a fictional team, projects and tasks.
 *
 *   bun run dev                 # in another terminal, with ZACK_DEV_OTP set
 *   bun scripts/seed-demo.ts
 *
 * Everything goes through the public API, except two date shifts that no
 * operation can make (tasks planned yesterday, backlog expiry), which are
 * written with SQL when DATABASE_URL is set. Re-running skips what already
 * exists. apps/web/src/server/seed-demo.e2e.test.ts runs it on every test run.
 */
import { SQL } from "bun";
import { seedEnglishWorkspace } from "./seed-demo-en.ts";

const langArgIndex = process.argv.indexOf("--lang");
const seedLang =
  ((langArgIndex >= 0 ? process.argv[langArgIndex + 1] : undefined) ??
    process.env.ZACK_SEED_LANG ??
    "de") === "en"
    ? "en"
    : "de";

const base = process.env.ZACK_URL ?? "http://localhost:4310";
const code = process.env.ZACK_DEV_OTP;
if (!code)
  throw new Error("Set ZACK_DEV_OTP to the dev server's fixed login code.");

type Client = { headers: Record<string, string> };

let authCounter = 1;
async function signIn(email: string): Promise<Client> {
  const ip = `10.42.0.${authCounter++}`;
  // Auth endpoints are rate limited; wait as long as the server asks.
  const post = async (path: string, body: unknown): Promise<Response> => {
    const response = await fetch(`${base}/api/auth${path}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        origin: base,
        "x-forwarded-for": ip,
      },
      body: JSON.stringify(body),
    });
    if (response.status !== 429) return response;
    const wait = Number(response.headers.get("x-retry-after") ?? 10);
    console.log(`Rate limited, waiting ${wait}s …`);
    await Bun.sleep(wait * 1000 + 500);
    return post(path, body);
  };
  const sent = await post("/email-otp/send-verification-otp", {
    email,
    type: "sign-in",
  });
  if (!sent.ok)
    throw new Error(
      `Login code for ${email}: ${sent.status} ${await sent.text()}`,
    );
  const signed = await post("/sign-in/email-otp", { email, otp: code });
  if (!signed.ok)
    throw new Error(
      `Sign-in ${email}: ${signed.status} ${await signed.text()}`,
    );
  const cookie = signed.headers
    .getSetCookie()
    .map((line) => line.split(";")[0])
    .join("; ");
  return { headers: { cookie, origin: base } };
}

const bearer = (token: string): Client => ({
  headers: { authorization: `Bearer ${token}` },
});

class OpFailure extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

async function op(
  client: Client,
  name: string,
  input: Record<string, unknown> = {},
  // biome-ignore lint/suspicious/noExplicitAny: the seed reads loosely typed JSON
): Promise<any> {
  const response = await fetch(`${base}/api/v1/op/${name}`, {
    method: "POST",
    headers: { "content-type": "application/json", ...client.headers },
    body: JSON.stringify(input),
  });
  const result = await response.json();
  if (!result.ok)
    throw new OpFailure(result.error.code, `${name}: ${result.error.message}`);
  return result.data;
}

async function exists<T>(run: Promise<T>) {
  try {
    return await run;
  } catch (error) {
    if (error instanceof OpFailure && error.code === "conflict") return null;
    throw error;
  }
}

const day = (offset: number) => {
  const date = new Date();
  date.setDate(date.getDate() + offset);
  return date.toISOString().slice(0, 10);
};
const monthsAgo = (months: number, dayOfMonth: number) => {
  const date = new Date();
  date.setMonth(date.getMonth() - months, dayOfMonth);
  date.setHours(10, 0, 0, 0);
  return date.toISOString();
};

// Shared pages are provisioned on the first sign-in.
if (process.env.DATABASE_URL) {
  const db = new SQL(process.env.DATABASE_URL);
  try {
    await db`insert into workspace_settings(default_language) select ${seedLang} where not exists(select 1 from actor) on conflict(id) do update set default_language=excluded.default_language`;
  } finally {
    await db.close();
  }
}
// People. The first sign-in becomes the owner.
const toni = await signIn("toni@example.test");
const seeded = await op(toni, "task.list", {
  tag: "demo",
  statuses: ["draft", "backlog", "todo", "doing", "review", "done", "trash"],
  limit: 1,
});
if (seeded.length) {
  const tags: string[] = seeded[0].tags ?? [];
  const marked = ["de", "en"].find((lang) => tags.includes(`demo-${lang}`));
  // Older seeds predate the language tag; their company project has a language-specific slug.
  const seededLang =
    marked ??
    ((await op(toni, "project.list", { tier: "firma", archived: true })).some(
      (p: { slug: string }) => p.slug === "company",
    )
      ? "en"
      : "de");
  if (seededLang !== seedLang)
    throw new Error(
      `Demo already seeded in ${seededLang}. Use a fresh database for ${seedLang}.`,
    );
}
const jonas = await signIn("jonas@example.test");
const mara = await signIn("mara@example.test");
const lea = await signIn("lea@example.test");
const me = await op(toni, "me");
const handles = Object.fromEntries(
  await Promise.all(
    [jonas, mara, lea].map(
      async (client) => [(await op(client, "me")).handle, client] as const,
    ),
  ),
);
const H = {
  toni: me.handle as string,
  jonas: Object.keys(handles)[0] as string,
  mara: Object.keys(handles)[1] as string,
  lea: Object.keys(handles)[2] as string,
};
const names: Record<string, string> = {
  [H.toni]: "Toni Hartwig",
  [H.jonas]: "Jonas Weber",
  [H.mara]: "Mara Lindqvist",
  [H.lea]: "Lea Sommer",
};
for (const [handle, name] of Object.entries(names))
  await op(toni, "actor.update", { handle, name }).catch(() => undefined);

// A new workspace starts with its optional areas off; the demo fills them all.
for (const area of await op(toni, "area.list"))
  if (!area.enabled)
    await op(toni, "area.set", { area: area.id, enabled: true });

// Agents and their tokens.
await exists(
  op(toni, "agent.create", { handle: "claude-toni", name: "Claude (Toni)" }),
);
await exists(
  op(jonas, "agent.create", { handle: "codex-jonas", name: "Codex (Jonas)" }),
);
await exists(
  op(mara, "agent.create", { handle: "ops-mara", name: "Ops (Mara)" }),
);
const claudeToken = (
  await op(toni, "token.create", { name: "demo", actor: "claude-toni" })
).token;
const codexToken = (
  await op(jonas, "token.create", { name: "demo", actor: "codex-jonas" })
).token;
const opsToken = (
  await op(mara, "token.create", { name: "demo", actor: "ops-mara" })
).token;
const claude = bearer(claudeToken);
const codex = bearer(codexToken);
const ops = bearer(opsToken);

if (seedLang === "en") {
  if (!seeded.length) {
    await seedEnglishWorkspace({
      op,
      exists,
      day,
      monthsAgo,
      toni,
      jonas,
      mara,
      lea,
      claude,
      codex,
      ops,
      H,
    });
  } else {
    console.log("English demo tasks already present.");
  }
  console.log(
    `claude-toni token: ${claudeToken}\ncodex-jonas token:  ${codexToken}`,
  );
  process.exit(0);
}

await op(toni, "language.set", { language: "de", workspace: true }).catch(
  () => undefined,
);
for (const person of [toni, jonas, mara, lea])
  await op(person, "language.set", { language: "de" }).catch(() => undefined);

async function seedPortfolio() {
  const fixtures = [
    {
      kind: "produkt",
      title: "Lichtpartitur",
      project: "farnquadrat",
      status: "aktiv",
      summary:
        "Zeigt dem Pultteam die Lichtwechsel für jede Szene in Spielreihenfolge.",
      notes:
        "### Nächster Schritt\n\n- Warteliste in zwei weiteren Theatern öffnen.\n- Preisblatt aus dem Pilot ableiten.",
      value: 5,
      effort: 3,
      confidence: 5,
    },
    {
      kind: "produkt",
      title: "Taktfächer",
      status: "läuft von selbst",
      summary: "Sortiert die Probenmarkierungen des Chors nach Stück und Takt.",
      notes:
        "Der Chor kann die Taktliste für eine Stimme oder das ganze Ensemble drucken.",
      value: 4,
      effort: 2,
      confidence: 5,
    },
    {
      kind: "produkt",
      title: "Terminfenster",
      status: "geparkt",
      summary: "Ein Buchungsbaustein für kleine Teams.",
      notes:
        "Die Wiedervorlage funktioniert. Offen war zuletzt nur die Anbindung an einen zweiten Kalender.",
      value: 3,
      effort: 4,
      confidence: 3,
    },
    {
      kind: "produkt",
      title: "Listensteg",
      status: "eingestellt",
      summary: "Der erste Importer für Listen aus alten Portalen.",
      value: 2,
      effort: 4,
      confidence: 4,
    },
    {
      kind: "kontakt",
      title: "Demokontakt Flimmerhut",
      summary: "Leitet die Schattenspielgruppe Flimmerhut.",
      relationship: "Wir kennen uns aus zwei Pilot-Workshops.",
      useFor: "Öffnet den Zugang zu weiteren Spielgruppen.",
      lastContact: day(-1),
      value: 5,
      effort: 2,
      confidence: 5,
    },
    {
      kind: "kontakt",
      title: "Demokontakt Rundmail",
      summary: "Betreut die Rundmail der offenen Töpferwerkstätten.",
      relationship: "Seit einem gemeinsamen Datenworkshop im Austausch.",
      useFor: "Kann eine Ausgabe an 68 Ofenwarte schicken.",
      lastContact: day(-3),
      value: 5,
      effort: 2,
      confidence: 4,
    },
    {
      kind: "kontakt",
      title: "Demokontakt Einführung",
      summary: "Übernimmt die Einführung in kleinen Teams.",
      useFor: "Hilft beim Test neuer Abläufe im Büro.",
      lastContact: day(-9),
      value: 4,
      effort: 1,
      confidence: 4,
    },
    {
      kind: "hebel",
      title: "Pilotnotiz",
      status: "automatisiert",
      summary: "Ein kurzer Beitrag aus einem echten Ablauf.",
      expectedEffect: "Mehr passende Demos über praktische Beispiele.",
      notes:
        "### Vorlage\n\nEin Problem, ein Kniff, ein Ergebnis. Der Entwurf läuft über Zack zur Freigabe.",
      value: 5,
      effort: 1,
      confidence: 4,
    },
    {
      kind: "hebel",
      title: "Partner-Rundmail",
      status: "läuft",
      summary: "Eine kompakte Vorstellung über den Verteiler eines Partners.",
      expectedEffect: "Zehn passende Gespräche aus der ersten Ausgabe.",
      value: 5,
      effort: 2,
      confidence: 4,
    },
    {
      kind: "hebel",
      title: "Sprechstunde für Piloten",
      status: "idee",
      summary: "Ein fester Termin für Fragen aus den Pilotteams.",
      expectedEffect: "Weniger Rückfragen beim Einstieg in die Pilotphase.",
      value: 3,
      effort: 3,
      confidence: 3,
    },
  ];
  const existing = new Map<string, { id: string }>(
    (await op(toni, "asset.list", { tag: "demo-asse" })).map(
      (item: { id: string; title: string }) => [item.title, item],
    ),
  );
  for (const fixture of fixtures) {
    if (!existing.has(fixture.title))
      existing.set(
        fixture.title,
        await op(toni, "asset.create", { ...fixture, tags: ["demo-asse"] }),
      );
  }
  const id = (title: string) => {
    const row = existing.get(title);
    if (!row) throw new Error(`Missing demo asset ${title}`);
    return row.id;
  };
  const ref = (title: string) => `asset:${id(title)}`;
  for (const [product, label, values] of [
    ["Lichtpartitur", "Spielende Bühnen", [2, 4, 7, 9]],
    ["Taktfächer", "Markierte Stellen", [16, 29, 52, 73]],
    ["Terminfenster", "Testteams", [1, 2, 4]],
  ] as const) {
    const asset = await op(toni, "asset.get", { id: id(product) });
    for (const [index, value] of values.entries()) {
      if (
        !asset.metrics.some(
          (metric: { label: string; value: number }) =>
            metric.label === label && metric.value === value,
        )
      )
        await op(toni, "asset.metric", {
          id: id(product),
          label,
          value,
          at: day(-7 * (values.length - 1 - index)),
        });
    }
  }
  for (const [from, to, label] of [
    [ref("Demokontakt Flimmerhut"), ref("Lichtpartitur"), "öffnet die Tür"],
    [ref("Demokontakt Flimmerhut"), ref("Pilotnotiz"), "liefert Beispiele"],
    [ref("Demokontakt Rundmail"), ref("Partner-Rundmail"), "teilt im Netzwerk"],
    [ref("Partner-Rundmail"), ref("Taktfächer"), "stellt vor"],
    [ref("Pilotnotiz"), ref("Lichtpartitur"), "zeigt den Ablauf"],
    [ref("Demokontakt Einführung"), ref("Terminfenster"), "hat getestet"],
    [ref("Lichtpartitur"), "project:farnquadrat", "gehört zu"],
  ])
    await exists(op(toni, "link.add", { from, to, label }));
  const wins = [
    {
      sentence:
        "Zum ersten Mal konnten wir alle Lichtwechsel vor dem Ausladen auf dem Probepult durchgehen.",
      kind: "lob",
      contactId: id("Demokontakt Flimmerhut"),
      of: ref("Lichtpartitur"),
      pinned: true,
      at: day(-1),
    },
    {
      sentence: "Neun Bühnen nutzen die Lichtpartitur beim Gastspiel.",
      kind: "zahlender-kunde",
      of: ref("Lichtpartitur"),
      at: day(-2),
    },
    {
      sentence: "Die erste Partner-Rundmail ist an 68 Ofenwarte rausgegangen.",
      kind: "meilenstein",
      contactId: id("Demokontakt Rundmail"),
      of: ref("Partner-Rundmail"),
      at: day(-4),
    },
    {
      sentence:
        "Taktfächer hat 73 markierte Stellen aus den Chormappen gesammelt.",
      kind: "zahl",
      of: ref("Taktfächer"),
      at: day(-6),
    },
    {
      sentence: "Vier Teams haben Termine über das Buchungsfenster vergeben.",
      kind: "launch",
      of: ref("Terminfenster"),
      pinned: true,
      at: day(-30),
    },
    {
      sentence:
        "Die Spielgruppe nimmt die Lichtpartitur zur nächsten Tournee mit.",
      kind: "abschluss",
      contactId: id("Demokontakt Flimmerhut"),
      of: ref("Lichtpartitur"),
      at: day(-12),
    },
  ];
  const recorded = new Set(
    (await op(toni, "win.list")).map(
      (win: { sentence: string }) => win.sentence,
    ),
  );
  for (const win of wins)
    if (!recorded.has(win.sentence)) await op(toni, "win.add", win);

  const scheduled = new Set(
    (await op(toni, "routine.list")).map(
      (routine: { title: string }) => routine.title,
    ),
  );
  for (const [title, body, assignee, time, weekdays, assetId, by, note] of [
    [
      "Pilotnotiz vorbereiten",
      "Such einen hilfreichen Ablauf und schreib drei Stichpunkte für die nächste Ausgabe.",
      "claude-toni",
      "09:15",
      [1, 2, 3, 4, 5],
      id("Pilotnotiz"),
      claude,
      "Entwurf über den Posteingang in der Wiki-Notiz abgelegt.",
    ],
    [
      "Rückmeldungen aus der Rundmail einsammeln",
      "Trag Antworten und passende Einführungen in die Kontaktliste ein.",
      H.toni,
      "10:00",
      [3],
      id("Partner-Rundmail"),
      toni,
      "Drei Antworten erfasst und einen Demo-Termin vereinbart.",
    ],
  ] as const) {
    if (scheduled.has(title)) continue;
    const routine = await op(toni, "routine.create", {
      title,
      body,
      assignee,
      project: "farnquadrat",
      time,
      weekdays,
      assetId,
    });
    const run = await op(toni, "routine.run", { id: routine.id });
    if (!run.task) continue;
    // An agent leaves a handover before it finishes; a person need not.
    if (by === claude)
      await op(claude, "task.stand", {
        id: run.task,
        goal: "Drei Stichpunkte zu einem gelungenen Lichtwechsel für die nächste Ausgabe.",
        done: "Lichtwechsel für die Waldszene ausgewählt und drei Stichpunkte entworfen.",
        next: "Toni liest den Entwurf gegen und gibt ihn für die Ausgabe frei.",
        where: "Wiki-Notiz zur Pilotnotiz, Entwurf liegt im Posteingang.",
        open: "Ob das Beispiel genug anonymisiert ist, entscheidet Toni. Die Ausgabe der Vorwoche bleibt unverändert.",
      });
    await op(by, "task.status", { id: run.task, status: "done", note });
  }
  console.log("Seeded Asse products, contacts, levers, wins and routines.");
}

if (seeded.length) {
  await seedPortfolio();
  console.log("Demo tasks already present.");
  console.log(
    `claude-toni token: ${claudeToken}\ncodex-jonas token:   ${codexToken}`,
  );
  process.exit(0);
}

// Projects in three tiers.
const projects = [
  { slug: "firma", name: "Firma", tier: "firma", sort: 0 },
  {
    slug: "tonregal",
    name: "Tonregal",
    tier: "produkt",
    focus: "produkt",
    sort: 0,
  },
  {
    slug: "farnquadrat",
    name: "Farnquadrat",
    tier: "produkt",
    focus: "sales",
    sort: 1,
  },
  {
    slug: "glutbogen",
    name: "Glutbogen",
    tier: "produkt",
    focus: "produkt",
    sort: 2,
  },
  {
    slug: "flockentakt",
    name: "Töpferei Flockentakt",
    tier: "beratung",
    sort: 0,
  },
  {
    slug: "flockentakt-brennplan",
    name: "Brennplan",
    tier: "beratung",
    parent: "flockentakt",
    sort: 0,
  },
  {
    slug: "flockentakt-migration",
    name: "Datenmigration",
    tier: "beratung",
    parent: "flockentakt",
    sort: 1,
  },
];
for (const project of projects)
  await exists(op(toni, "project.create", project));
await op(toni, "project.status", {
  slug: "farnquadrat",
  text: "Pilot mit drei Bühnen läuft. Fokus bis Jahresende: Vertrieb und Preisblatt.",
});
await op(toni, "project.status", {
  slug: "tonregal",
  text: "Version 2.4 in Arbeit, Release für Mitte Dezember geplant.",
});

type Seed = {
  title: string;
  by?: Client;
  body?: string;
  assignee?: string | null;
  project?: string;
  side?: "sales" | "produkt";
  weight?: "big" | "hard" | "easy";
  priority?: "low" | "mid" | "high";
  dueOn?: string;
  options?: string[];
  status?: "draft" | "todo" | "backlog";
  tags?: string[];
};
let created = 0;
const create = async ({
  by = toni,
  tags = [],
  ...task
}: Seed): Promise<number> => {
  created += 1;
  return (
    await op(by, "task.create", { ...task, tags: ["demo", "demo-de", ...tags] })
  ).num;
};
const status = (by: Client, id: number, next: string, note?: string) =>
  op(by, "task.status", { id, status: next, ...(note ? { note } : {}) });

// Toni's day.
const angebot = await create({
  title:
    "Angebot für die Töpferei Flockentakt finalisieren und vor Mittwoch rausschicken",
  body: "Leistungsumfang Brennplan plus Migration, Tagessätze wie besprochen. Rabatt nur bei Laufzeit über 12 Monate.",
  project: "flockentakt",
  weight: "hard",
  priority: "high",
  dueOn: day(2),
});
await create({
  title: "Umsatzsteuer-Voranmeldung November freigeben",
  project: "firma",
  priority: "high",
  dueOn: day(0),
});
const release = await create({
  title: "Release-Notes 2.4 gegenlesen",
  project: "tonregal",
  side: "produkt",
  dueOn: day(1),
});
const demo = await create({
  title: "Demo-Termin mit Bühne Flimmerhut vorbereiten",
  project: "farnquadrat",
  side: "sales",
  dueOn: day(3),
});
const preis = await create({
  by: claude,
  title: "Preisblatt Farnquadrat: Staffel für Tourneebühnen festlegen",
  body: "Zwei Bühnen fragen nach dem Preis pro Spielort. Eine Reisegruppe möchte einen Tourneepass.",
  assignee: H.toni,
  project: "farnquadrat",
  side: "sales",
  weight: "hard",
  options: ["Pro Stück", "Pro Spielort", "Tourneepass"],
  tags: ["trailer-inbox-question"],
});
await op(toni, "task.approve", { id: preis }).catch(() => undefined);

// Active handover task with rich Stand (claude-toni -> Toni -> Jonas).
const handoverTask = await create({
  by: claude,
  title: "Lichttest für Flimmerhut live schalten",
  body: "Probepult im Probenraum absichern, Prüfbericht fertigstellen und an Toni übergeben.",
  assignee: "claude-toni",
  project: "farnquadrat",
  side: "produkt",
  weight: "easy",
  priority: "high",
  dueOn: day(1),
});
await op(toni, "task.approve", { id: handoverTask }).catch(() => undefined);
await status(claude, handoverTask, "doing");
await op(claude, "task.stand", {
  id: handoverTask,
  goal: "Lichttest läuft im Pilotbetrieb von Flimmerhut, ohne die Saalbeleuchtung einzuschalten.",
  done: "Pultsperre eingebaut, 14 Integrationsprüfungen grün, Staging-Log geprüft.",
  next: "Toni prüft die Pultsperre, danach schaltet Jonas das Paket im Probenraum frei.",
  where:
    "Branch feat/lichtprobe (Commit 8c4e12), Ablauf im Wiki unter /wiki/farnquadrat-architektur.",
  open: "Das Saalpult erst nach der Freigabe am Freitag anbinden. Die gespeicherten Szenen bleiben erhalten.",
});
await op(claude, "task.assign", { id: handoverTask, assignee: H.toni });

// Meeting-derived draft waiting in Toni's Inbox.
await create({
  by: claude,
  title: "Lichttest mit Flimmerhut für Donnerstag ansetzen",
  body: "- Probepult im Probenraum freischalten\n- Dreizeiler für die Spielleitung vorbereiten\n- Staging-Logs am Freitag mit Mara prüfen",
  assignee: H.toni,
  project: "farnquadrat",
  side: "sales",
  dueOn: day(2),
  tags: ["trailer-inbox-meeting"],
});
const onboarding = await create({
  title: "Onboarding-Doku für Lea aktualisieren",
  project: "firma",
  priority: "low",
});
const kilnprofiles = await create({
  title: "Glutbogen: Brennzeiten pro Ofenprofil einstellen",
  project: "glutbogen",
  side: "produkt",
  weight: "big",
});
const vertrag = await create({
  title: "Rahmenvertrag mit dem neuen Hosting-Anbieter prüfen",
  body: "Die Bühne braucht die Lichtpartitur auch bei Gastspielen. Vor der Unterschrift klären wir, wer bei einem Ausfall erreichbar ist.",
  project: "firma",
  weight: "hard",
});
const interview = await create({
  title: "Feedback zum Bewerbungsgespräch Frontend an Mara schicken",
  project: "firma",
});
const datenschutz = await create({
  title:
    "Datenschutz-Folgenabschätzung für den Brennplan mit der externen Beraterin durchgehen und Punkte übernehmen",
  project: "flockentakt-brennplan",
  weight: "hard",
});
for (const id of [angebot, release]) await status(toni, id, "doing");
await op(toni, "task.block", {
  id: vertrag,
  text: "Warten auf die überarbeitete SLA-Anlage vom Anbieter.",
});

// Assigned to Toni by others (inbox items).
const review = await create({
  by: jonas,
  title: "Code-Review: neue Rechteverwaltung im Tonregal",
  assignee: H.toni,
  project: "tonregal",
  side: "produkt",
});
await create({
  by: mara,
  title: "Mahnlauf Q4: zwei offene Rechnungen klären",
  assignee: H.toni,
  project: "firma",
  priority: "high",
});

// Agent drafts for Toni to approve.
const draftA = await create({
  by: claude,
  title: "Follow-up-Mail an Bühne Flimmerhut nach der Demo",
  body: "Zusammenfassung der Demo, nächste Schritte, Link zum Preisblatt.",
  assignee: H.toni,
  project: "farnquadrat",
  side: "sales",
});
await create({
  by: claude,
  title: "Testdaten für Migration Flockentakt anonymisieren",
  assignee: H.toni,
  project: "flockentakt-migration",
});
await create({
  by: claude,
  title: "Changelog aus den Commits der letzten zwei Wochen erzeugen",
  assignee: "claude-toni",
  project: "tonregal",
  side: "produkt",
});

// Team work.
const migration = await create({
  by: jonas,
  title: "Datenmigration Flockentakt: alte Brennkurven exportieren",
  project: "flockentakt-migration",
  weight: "big",
  priority: "high",
});
await status(
  jonas,
  migration,
  "done",
  "Export über 640 Brennkurven abgeschlossen, Prüfsummen stimmen.",
);
const sso = await create({
  by: jonas,
  title: "SSO-Anbindung für den Brennplan",
  project: "flockentakt-brennplan",
  weight: "hard",
});
await status(jonas, sso, "doing");
await op(jonas, "task.block", {
  id: sso,
  text: "Die Werkstatt muss den Testzugang freischalten.",
});
const rechte = await create({
  by: jonas,
  title: "Rechteverwaltung: Rollen pro Werkstatt",
  project: "tonregal",
  side: "produkt",
  weight: "big",
});
await status(jonas, rechte, "doing");
const parser = await create({
  by: jonas,
  title: "Parser für Lichtlisten auf das neue Format umstellen",
  assignee: "codex-jonas",
  project: "farnquadrat",
  side: "produkt",
});
await status(codex, parser, "doing");
await create({
  by: jonas,
  title: "Flaky Test im Import-Modul stabilisieren",
  assignee: "codex-jonas",
  project: "tonregal",
  side: "produkt",
});
const landing = await create({
  by: mara,
  title: "Landingpage Farnquadrat: Referenzen einbauen",
  project: "farnquadrat",
  side: "sales",
});
await status(mara, landing, "doing");
await create({
  by: mara,
  title: "Newsletter Dezember schreiben",
  project: "firma",
  dueOn: day(4),
});
const messe = await create({
  by: mara,
  title: "Messestand auf der Gastspielbörse im März buchen?",
  project: "farnquadrat",
  side: "sales",
  options: ["Ja, kleiner Stand", "Ja, mit Vortrag", "Dieses Jahr nicht"],
});
await op(mara, "task.answer", { id: messe, answer: "Ja, mit Vortrag" });
const index = await create({
  by: lea,
  title: "Glutbogen: Brennkurven nachts zusammenführen",
  project: "glutbogen",
  side: "produkt",
});
await status(lea, index, "doing");
await create({
  by: lea,
  title: "Glutbogen: Übersicht für abgebrochene Brände",
  project: "glutbogen",
  side: "produkt",
  priority: "high",
});
await create({
  by: lea,
  title: "Kundeninterviews Glutbogen auswerten",
  project: "glutbogen",
  side: "sales",
  options: ["Preis zuerst", "Funktionen zuerst"],
});
const done1 = await create({
  by: mara,
  title: "Weihnachtskarten bestellen",
  project: "firma",
});
await status(mara, done1, "done");
const done2 = await create({
  by: lea,
  title: "Temperaturkurve in Glutbogen korrigiert",
  project: "glutbogen",
  side: "produkt",
});
await status(lea, done2, "done");
const done3 = await create({
  title: "Steuerberater-Termin vereinbart",
  project: "firma",
});
await status(toni, done3, "done");
const done4 = await create({
  by: jonas,
  title: "Staging-Umgebung auf Postgres 17 gehoben",
  project: "tonregal",
  side: "produkt",
});
await status(jonas, done4, "done");

// More team work, so the lists are not empty.
for (const seed of [
  {
    by: mara,
    title: "Rechnungsvorlage auf neues Logo umstellen",
    project: "firma",
  },
  {
    by: mara,
    title: "Fallstudie Chor Rollenkorb schreiben",
    project: "farnquadrat",
    side: "sales",
  },
  {
    by: jonas,
    title: "Brennplan: Upload großer PDFs in Teilen",
    project: "flockentakt-brennplan",
    weight: "hard",
  },
  {
    by: jonas,
    title: "Migration: Zuordnung der Ofennummern prüfen",
    project: "flockentakt-migration",
    assignee: H.lea,
  },
  {
    by: lea,
    title: "Glutbogen: Temperatursprünge im Protokoll markieren",
    project: "glutbogen",
    side: "produkt",
    assignee: "codex-jonas",
  },
  {
    by: lea,
    title: "Glutbogen: Preisseite entwerfen",
    project: "glutbogen",
    side: "sales",
    priority: "low",
  },
  {
    by: jonas,
    title: "Tonregal: Glasurkarten als PDF drucken",
    project: "tonregal",
    side: "produkt",
    dueOn: day(6),
  },
  {
    by: mara,
    title: "Jahresabschluss: Unterlagen an den Steuerberater",
    project: "firma",
    weight: "hard",
    dueOn: day(10),
  },
] as Seed[])
  await create(seed);

// Backlog with different days left, and trash.
const backlog = [
  await create({
    title: "Team-Offsite im Frühjahr planen",
    project: "firma",
    status: "backlog",
  }),
  await create({
    title: "Farnquadrat: Video-Tutorial für Bühnenteams",
    project: "farnquadrat",
    side: "sales",
    status: "backlog",
  }),
  await create({
    by: jonas,
    title: "Tonregal: Dark Mode für Druckansicht",
    project: "tonregal",
    side: "produkt",
    status: "backlog",
  }),
  await create({
    by: lea,
    title: "Glutbogen: Export als CSV",
    project: "glutbogen",
    side: "produkt",
    status: "backlog",
  }),
  await create({
    by: mara,
    title: "Alte Domains kündigen",
    project: "firma",
    priority: "low",
    status: "backlog",
  }),
];
const trash1 = await create({ title: "Faxgerät abmelden", project: "firma" });
await status(toni, trash1, "trash");
const trash2 = await create({
  by: claude,
  title: "Doppelte Rechnungsnummern prüfen",
  assignee: H.toni,
  project: "firma",
});
await op(toni, "task.reject", {
  id: trash2,
  reason: "Gibt es nicht, war ein Importfehler.",
});

// Open to anyone on the team. An omitted assignee would give the task to its creator.
for (const task of [
  { title: "Lichtwechsel für die Zugabe notieren", project: "farnquadrat" },
  { title: "Glasurproben für den Katalog fotografieren", project: "tonregal" },
  { title: "Brennkurve der neuen Schalen vergleichen", project: "glutbogen" },
]) {
  await create({ ...task, assignee: null, status: "todo" });
}

// Comments, agent notes and a suggestion.
await op(jonas, "comment.add", {
  id: angebot,
  text: "Migration bitte als Festpreis anbieten, der Export ist ja schon durch.",
});
await op(claude, "comment.add", {
  id: angebot,
  text: "Entwurf der Leistungsbeschreibung liegt im Wiki unter Flockentakt. Offene Frage: Laufzeit 12 oder 24 Monate?",
});
await op(toni, "comment.add", {
  id: angebot,
  text: "24 Monate, Rabatt 5 Prozent.",
});
await op(codex, "comment.add", {
  id: parser,
  text: "Neues Format geparst, 76 von 79 Lichtlisten lesbar. In drei Listen fehlen die Zeiten für den Übergang.",
});
await op(mara, "comment.add", {
  id: preis,
  text: "Zwei Bühnen im Pilot haben nach 'Pro Spielort' gefragt.",
});
await op(lea, "comment.add", {
  id: kilnprofiles,
  text: "Ich kann das nächste Woche übernehmen.",
});
await op(claude, "task.update", {
  id: release,
  title: "Release-Notes 2.4 gegenlesen und Kundenmail vorbereiten",
});

// Links.
await op(toni, "task.link", { id: sso, to: datenschutz, kind: "blocks" });
await op(toni, "task.link", { id: angebot, to: migration, kind: "relates" });
await op(toni, "task.link", { id: demo, to: draftA, kind: "relates" });
await op(toni, "task.link", { id: rechte, to: review, kind: "relates" });

// Timeline with a gap of several months.
const timeline = [
  {
    project: "farnquadrat",
    kind: "milestone",
    level: 1,
    at: monthsAgo(9, 3),
    title: "Idee und erste Gespräche mit Bühnen",
  },
  {
    project: "farnquadrat",
    kind: "decision",
    level: 1,
    at: monthsAgo(8, 14),
    title: "Entscheidung: eigenes Produkt statt Beratung",
  },
  {
    project: "farnquadrat",
    kind: "meeting",
    level: 2,
    at: monthsAgo(2, 6),
    title: "Pilotstart mit drei Bühnen",
  },
  {
    project: "farnquadrat",
    kind: "call",
    level: 2,
    at: monthsAgo(1, 18),
    title: "Feedback-Call Chor Rollenkorb",
  },
  {
    project: "farnquadrat",
    kind: "decision",
    level: 1,
    at: monthsAgo(0, 2),
    title: "Fokus bis Jahresende auf Vertrieb",
  },
  {
    project: "tonregal",
    kind: "milestone",
    level: 1,
    at: monthsAgo(6, 10),
    title: "Version 2.0 veröffentlicht",
  },
  {
    project: "tonregal",
    kind: "commit",
    level: 3,
    at: monthsAgo(0, 4),
    title: "Rollenmodell im Hauptzweig",
  },
  {
    project: "flockentakt",
    kind: "mail",
    level: 2,
    at: monthsAgo(1, 25),
    title: "Anfrage der Töpferei zum Brennplan",
  },
  {
    project: "flockentakt",
    kind: "meeting",
    level: 1,
    at: monthsAgo(0, 3),
    title: "Kick-off vor Ort",
  },
];
for (const entry of timeline) await op(toni, "timeline.add", entry);

// A few short docs.
await exists(
  op(toni, "doc.create", {
    slug: "onboarding",
    title: "Onboarding",
    bodyMd:
      'Erste Woche: Zugänge, Kaffee, ein kleines Ticket pro Tag.\n\n## Wer hilft wobei\n\n| Thema | Person | Wann |\n| --- | --- | --- |\n| Laptop und Konten | Toni | Tag 1 |\n| Code und Reviews | Jonas | ab Tag 2 |\n| Kundentermine | Lea | ab Woche 2 |\n\n## Ablauf\n\n```mermaid\nflowchart TD\n  A[Vertrag] --> B[Laptop und Konten]\n  B --> C{Erste Aufgabe}\n  C -->|klein| D[Pairing mit Jonas]\n  C -->|größer| E[Planung mit Toni]\n  D --> F[Review]\n  E --> F\n```\n\n## Checkliste\n\n```html artifact\n<style>\n  body { font: 14px system-ui; margin: 12px; color: #e7e9ee; background: #0e1116; }\n  label { display: block; padding: 6px 0; }\n  p { color: #8b93a1; }\n</style>\n<label><input type="checkbox" /> Laptop eingerichtet</label>\n<label><input type="checkbox" /> Zugang zu Zack und Slack</label>\n<label><input type="checkbox" /> Erste Aufgabe erledigt</label>\n<p id="count">0 von 3 erledigt</p>\n<script>\n  const boxes = [...document.querySelectorAll("input")];\n  const count = document.getElementById("count");\n  for (const box of boxes)\n    box.onchange = () => {\n      count.textContent = boxes.filter((b) => b.checked).length + " von 3 erledigt";\n    };\n</script>\n```\n',
  }),
);
await exists(
  op(jonas, "doc.create", {
    slug: "release-prozess",
    title: "Release-Prozess",
    project: "tonregal",
    bodyMd:
      "1. Changelog schreiben\n2. Staging testen\n3. Freigabe durch Toni\n4. Kundenmail am Folgetag",
  }),
);
await exists(
  op(toni, "doc.create", {
    slug: "farnquadrat-architektur",
    title: "Farnquadrat: Architektur & Lichtprobe",
    project: "farnquadrat",
    bodyMd:
      "Gemeinsames Betriebshandbuch für Team und Agents rund um Farnquadrat.\n\n## Lichtprobe\n\n```mermaid\nflowchart LR\n  A[Neue Szene] --> B[Lichtwechsel setzen]\n  B --> C{Gastspiel?}\n  C -->|ja| D[Reisepult]\n  C -->|nein| E[Hauspult]\n  D --> F[Lichtfolge proben]\n  E --> F\n  F --> G[Regie gibt frei]\n```\n\n## Regeln für Agents\n\n- Lichtwechsel auf Staging immer am Probepult testen. Das Saalpult bleibt während der Probe gesperrt.\n- Zugangsdaten für Staging liegen in der Schlüsselsammlung `farnquadrat-staging` (`key.request`).\n- Vor jeder Übergabe einen vollständigen `Stand` mit Ziel, Erledigt, Nächster Schritt, Wo und Offen pflegen.\n",
  }),
);
await exists(
  op(toni, "doc.create", {
    slug: "flockentakt-leistungen",
    title: "Flockentakt: Leistungsbeschreibung",
    project: "flockentakt",
    bodyMd:
      "Brennplan mit Ofenprofilen und Platzvergabe für den nächsten Brand. Alte Brennkurven übernehmen.",
  }),
);

// A few completed weeks, a submitted sheet, and work in progress.
const agency = await op(toni, "client.create", {
  name: "Töpferei Flockentakt",
  address: "Glutbogenweg A\nDEMO-01 Demodorf",
  note: "Fiktiver Demokunde",
});
const theatre = await op(toni, "client.create", {
  name: "Bühne Flimmerhut",
  address: "Flimmerhutweg B\nDEMO-02 Demodorf",
  roundingMinutes: 6,
});
for (const [slug, client, rate, budget] of [
  ["flockentakt", agency.id, 14500, 3600],
  ["flockentakt-brennplan", agency.id, 14500, 5400],
  ["farnquadrat", theatre.id, 12000, 3000],
] as const) {
  await op(toni, "project.update", {
    slug,
    client,
    hourlyRateCents: rate,
    budgetMinutes: budget,
    billable: true,
  });
}
await op(toni, "time.settings_update", {
  companyName: "Farnquadrat Demowerk",
  companyAddress: "Farnquadratbogen C\nDEMO-03 Demodorf",
  defaultRateCents: 11000,
});
for (const [actor, hourlyRateCents, costRateCents] of [
  [H.toni, 15000, 7500],
  [H.jonas, 12500, 6000],
  [H.mara, 11000, 5500],
  [H.lea, 10500, 4800],
] as const) {
  await op(toni, "actor.update", {
    handle: actor,
    hourlyRateCents,
    costRateCents,
  });
}
const startOfWeek = new Date();
startOfWeek.setUTCHours(0, 0, 0, 0);
startOfWeek.setUTCDate(
  startOfWeek.getUTCDate() - ((startOfWeek.getUTCDay() + 6) % 7),
);
const demoTime = (weeksBack: number, weekday: number, hour: number) => {
  const at = new Date(startOfWeek);
  at.setUTCDate(at.getUTCDate() - 7 * weeksBack + weekday);
  at.setUTCHours(hour);
  return at.toISOString();
};
for (const weeksBack of [3, 2, 1]) {
  for (const [weekday, actor, task, duration, description] of [
    [0, H.toni, angebot, 95, "Leistungsumfang und Angebot abgestimmt"],
    [0, H.jonas, review, 160, "Rollen und Zugriffsrechte geprüft"],
    [1, H.mara, release, 130, "Änderungen für die Release-Notizen geprüft"],
    [2, H.lea, demo, 85, "Ablauf für die Kundendemo vorbereitet"],
    [
      3,
      H.jonas,
      datenschutz,
      205,
      "Maßnahmen zur Datenverarbeitung dokumentiert",
    ],
    [4, H.toni, angebot, 70, "Rückfragen der Töpferei beantwortet"],
  ] as const) {
    await op(toni, "time.add", {
      actor,
      task,
      duration,
      description,
      start: demoTime(weeksBack, weekday, 8),
    });
  }
}
await op(toni, "time.add", {
  actor: H.jonas,
  task: datenschutz,
  start: demoTime(1, 3, 9),
  duration: 80,
});
await op(toni, "time.add", {
  actor: H.lea,
  task: demo,
  start: demoTime(1, 5, 11),
  duration: 45,
  description: "Testlauf vor Kundentermin",
});
await op(jonas, "time.submit", { week: demoTime(1, 0, 0).slice(0, 10) });
const sampleWeek = demoTime(2, 0, 0).slice(0, 10);
await op(jonas, "time.submit", { week: sampleWeek });
await op(toni, "time.approve", { actor: H.jonas, week: sampleWeek });
const invoiceSample = await op(toni, "time.list", {
  actor: H.toni,
  project: "flockentakt",
  from: demoTime(1, 0, 0).slice(0, 10),
  to: demoTime(1, 6, 0).slice(0, 10),
  billable: true,
  invoiced: false,
  limit: 1,
});
if (invoiceSample.entries[0]) {
  // Invoicing freezes what the draft showed, so read it first.
  const ids = [invoiceSample.entries[0].id];
  const { revision } = await op(toni, "time.invoice_draft", { ids });
  await op(toni, "time.invoice", { ref: "DEMO-2026-04", ids, revision });
}
await op(mara, "time.start", {
  task: datenschutz,
  at: new Date(Date.now() - 13 * 3600000).toISOString(),
  description: "Checkliste für die Beratung überarbeiten",
});

// Ideenbörse: 12 fictional German B2B ideas across all stages.
const ideaSpecs = [
  // Funke (3)
  {
    client: toni,
    title: "Schattenriss-Album für die Figurenwerkstatt",
    summary:
      "Zu jeder Figur liegt ein Foto ihres Schattens neben der Bauzeichnung. So sieht die Truppe, welche Gelenke im Gegenlicht stören.",
    tags: ["keramik", "werkstatt"],
    stage: "funke" as const,
    votes: [toni, mara],
    ratings: [
      { client: toni, wert: 4, aufwand: 2, sicherheit: 2 },
      { client: jonas, wert: 3, aufwand: 2, sicherheit: 2 },
    ],
  },
  {
    client: claude,
    title: "Trockenbrett für frisch gedrehte Schalen",
    summary:
      "Eine Skizze des Regals zeigt, welche Stücke lederhart sind und wann sich der Fuß abdrehen lässt.",
    tags: ["keramik", "werkstatt"],
    stage: "funke" as const,
    votes: [jonas],
    ratings: [{ client: mara, wert: 5, aufwand: 4, sicherheit: 1 }],
  },
  {
    client: lea,
    title: "Einsätze zum Mitsingen auf der Probenaufnahme",
    summary:
      "Die Chorleitung setzt beim Anhören Marken. Jede Stimme springt vor der nächsten Probe direkt an ihren Einsatz.",
    tags: ["chor", "werkstatt"],
    stage: "funke" as const,
    votes: [lea, toni, jonas],
    ratings: [{ client: lea, wert: 4, aufwand: 3, sicherheit: 2 }],
  },
  // Auswahl (3)
  {
    client: toni,
    title: "Lichtplan für reisende Schattentheater",
    summary:
      "Eine Raumskizze zeigt noch vor dem Ausladen, wo die Leinwand und die Lampen der Truppe Platz haben.",
    briefForWhom: "Spielgruppen mit wechselnden Räumen und eigener Leinwand",
    briefProblem:
      "Der Abstand zwischen Lampe und Leinwand passt im neuen Raum oft erst beim zweiten Aufbau.",
    briefToday:
      "Die Gruppe zeichnet die Maße am Telefon auf die Rückseite des Gastspielplans.",
    briefSolution:
      "Eine maßstäbliche Skizze zeigt Lichtkegel, Leinwand und die Laufwege hinter den Figuren.",
    briefWhyNow: "Für die Wintertour stehen mehrere neue Säle im Spielplan.",
    tags: ["buehne", "werkstatt"],
    stage: "auswahl" as const,
    votes: [toni, jonas, mara, lea],
    ratings: [
      { client: toni, wert: 5, aufwand: 3, sicherheit: 3 },
      { client: jonas, wert: 4, aufwand: 3, sicherheit: 2 },
    ],
  },
  {
    client: jonas,
    title: "Stellprobe für den Chor vor dem Gastspiel",
    summary:
      "Aus einer Saalskizze und den Stimmgruppen entstehen mehrere Aufstellungen für die erste gemeinsame Probe.",
    briefForWhom: "Chöre mit wechselnden Gastspielorten",
    briefProblem:
      "Wer vom Rand den Dirigierplatz nicht sieht, verpasst den Einsatz. Das fällt oft erst beim Einsingen auf.",
    briefToday:
      "Die Leitung klebt für jede Stimme einen Zettel auf einen Sitzplan.",
    briefSolution:
      "Die Gruppe druckt den Stellplan mit Blickachsen aus und prüft ihn beim Aufbau.",
    tags: ["chor", "werkstatt"],
    stage: "auswahl" as const,
    votes: [jonas, mara],
    ratings: [
      { client: jonas, wert: 4, aufwand: 2, sicherheit: 3 },
      { client: mara, wert: 4, aufwand: 3, sicherheit: 2 },
    ],
  },
  {
    client: mara,
    title: "Mischkarte für Engoben am Werkstatttisch",
    summary:
      "Die Keramikgruppe hält Pigmentanteile und den Farbton nach dem Brand neben dem Foto der Probe fest.",
    tags: ["keramik", "werkstatt"],
    stage: "auswahl" as const,
    votes: [mara, lea],
    ratings: [{ client: mara, wert: 3, aufwand: 2, sicherheit: 3 }],
  },
  // Validierung (2 — both get running experiments below)
  {
    client: toni,
    title: "Glasurkatalog für die Probefliesen offener Töpferwerkstätten",
    summary:
      "Vor dem Anrühren suchen Töpfer eine passende Probefliese. Ein Fotokatalog zeigt für jede Fliese den Ton, die Glasur und die Brennkurve.",
    briefForWhom: "Töpfergruppen mit gemeinsamen Brennöfen und Glasurregalen",
    briefProblem:
      "Beim Aufräumen landen die Probefliesen und die zugehörigen Brennzettel oft in verschiedenen Regalen.",
    briefToday:
      "Bisher dreht man jede Fliese um und entziffert die Bleistiftnotiz auf der Rückseite.",
    briefSolution:
      "Ein Scan am Regal öffnet eine Bildergalerie, sortiert nach Ton und Brenntemperatur.",
    briefWhyNow:
      "Die Werkstätten teilen sich diesen Winter einen Ofen und brauchen eine gemeinsame Glasurliste.",
    tags: ["keramik", "werkstatt"],
    stage: "validierung" as const,
    votes: [toni, jonas, mara, lea],
    ratings: [
      { client: toni, wert: 5, aufwand: 2, sicherheit: 4 },
      { client: jonas, wert: 5, aufwand: 3, sicherheit: 4 },
      { client: lea, wert: 4, aufwand: 2, sicherheit: 4 },
    ],
  },
  {
    client: lea,
    title: "Probenkarte für Chöre beim Einstudieren neuer Partituren",
    summary:
      "Die Stimmen markieren heikle Takte auf ihren eigenen Notenblättern. Eine gemeinsame Karte sammelt die Stellen für den nächsten Probenabend.",
    briefForWhom:
      "Chöre, die mehrere neue Stücke für denselben Abend einstudieren",
    briefProblem:
      "Nach der Probe fehlen beim Einsingen die Taktzahlen, an denen einzelne Stimmen noch hängen.",
    briefToday: "Die Chorleitung sammelt lose Zettel vom Notenständer ein.",
    briefSolution:
      "Auf der Probenkarte kommen Taktzahl und Stimme zusammen. Die Leitung hakt geprobte Stellen ab.",
    tags: ["chor", "werkstatt"],
    stage: "validierung" as const,
    votes: [lea, toni, mara],
    ratings: [
      { client: lea, wert: 4, aufwand: 2, sicherheit: 3 },
      { client: toni, wert: 4, aufwand: 2, sicherheit: 3 },
    ],
  },
  // Bauen (2)
  {
    client: toni,
    title: "Regalschilder für die Musterkisten",
    summary:
      "Ein Ausdruck am Fach zeigt, welche Fliesen hineingehören und welche Glasuren die Werkstatt zuletzt gebrannt hat.",
    tags: ["keramik", "werkstatt"],
    project: "tonregal",
    stage: "bauen" as const,
    votes: [toni, jonas, mara],
    ratings: [
      { client: toni, wert: 5, aufwand: 2, sicherheit: 5 },
      { client: jonas, wert: 5, aufwand: 2, sicherheit: 5 },
    ],
  },
  {
    client: jonas,
    title: "Übergabetafel für Requisiten während einer Bühnenvorstellung",
    summary:
      "Auf jeder Szenenkarte steht, wer eine Requisite auf die Bühne bringt und wohin sie nach dem Abgang gehört.",
    tags: ["buehne", "werkstatt"],
    project: "farnquadrat",
    stage: "bauen" as const,
    votes: [jonas, toni],
    ratings: [{ client: jonas, wert: 4, aufwand: 1, sicherheit: 5 }],
  },
  // Geparkt (1)
  {
    client: mara,
    title: "Faltkulissen für Gastspiele vor Ort ausleihen",
    summary:
      "Ein Bühnenplan zeigt, welche Faltwände vor Ort lagern und durch welche Türen sie beim Aufbau passen.",
    tags: ["buehne", "werkstatt"],
    stage: "geparkt" as const,
    votes: [mara],
    ratings: [{ client: mara, wert: 3, aufwand: 3, sicherheit: 2 }],
  },
  // Verworfen (1)
  {
    client: jonas,
    title: "Reisegestell für Handglocken bei Gastspielen kleiner Ensembles",
    summary:
      "Im Klappgestell bleiben die Glocken in Spielreihenfolge, wenn das Ensemble den Saal wechselt.",
    tags: ["chor", "werkstatt"],
    stage: "verworfen" as const,
    votes: [jonas],
    ratings: [
      { client: jonas, wert: 2, aufwand: 3, sicherheit: 4 },
      { client: toni, wert: 2, aufwand: 3, sicherheit: 4 },
    ],
  },
];

const seededIdeas: Record<string, { id: string; num: number }> = {};
for (const spec of ideaSpecs) {
  const createdIdea = await op(spec.client, "idea.create", {
    title: spec.title,
    summary: spec.summary,
    briefForWhom: spec.briefForWhom,
    briefProblem: spec.briefProblem,
    briefToday: spec.briefToday,
    briefSolution: spec.briefSolution,
    briefWhyNow: spec.briefWhyNow,
    tags: spec.tags,
    project: spec.project,
    owner: spec.client === claude ? H.toni : undefined,
  });
  seededIdeas[spec.title] = { id: createdIdea.id, num: createdIdea.num };
  if (createdIdea.draft) {
    await op(toni, "idea.approve", { id: createdIdea.num });
  }
  if (spec.stage === "auswahl" || spec.stage === "validierung") {
    await op(toni, "idea.stage", { id: createdIdea.num, stage: spec.stage });
  }
  for (const voter of spec.votes)
    await op(voter, "idea.vote", { id: createdIdea.num });
  for (const r of spec.ratings)
    await op(r.client, "idea.rate", {
      id: createdIdea.num,
      wert: r.wert,
      aufwand: r.aufwand,
      sicherheit: r.sicherheit,
    });
}

// Assumptions, experiments, evidence and decisions on key ideas
const stagePlan = seededIdeas["Lichtplan für reisende Schattentheater"];
const stageAssumption = await op(toni, "assumption.add", {
  idea: stagePlan.num,
  statement:
    "Reisende Gruppen zeichnen Lichtkegel vor der Stellprobe in den Plan ein.",
  kind: "wollen",
  importance: "hoch",
  uncertainty: "hoch",
});
await op(toni, "assumption.add", {
  idea: stagePlan.num,
  statement:
    "Die Spielleitung bringt für jeden neuen Saal einen bemaßten Grundriss mit.",
  kind: "zahlen",
  importance: "hoch",
  uncertainty: "hoch",
});
await op(jonas, "assumption.add", {
  idea: stagePlan.num,
  statement:
    "Die Abstände aus dem Plan stimmen beim Aufbau bis auf eine Handbreit.",
  kind: "bauen",
  importance: "hoch",
  uncertainty: "niedrig",
});
await op(claude, "evidence.add", {
  idea: stagePlan.num,
  assumption: stageAssumption.id,
  kind: "wettbewerber",
  text: "Beim Aufbau in einer Aula reichte das Papiermodell aus. Im niedrigen Nebenraum fehlte die Höhe der Lampe.",
  verdict: "stuetzt",
  strength: "meinung",
  sourceLabel: "Aufbaunotiz aus der Aula",
});

// Validierung #1: Glaze catalogue (running landingpage-test, rich evidence)
const glazeIdea =
  seededIdeas["Glasurkatalog für die Probefliesen offener Töpferwerkstätten"];
const glazeAssumption = await op(toni, "assumption.add", {
  idea: glazeIdea.num,
  statement:
    "Mindestens 13 Prozent der Besucher reichen nach dem Blick in die Galerie eine Probefliese ein.",
  kind: "wollen",
  importance: "hoch",
  uncertainty: "hoch",
});
await op(toni, "assumption.add", {
  idea: glazeIdea.num,
  statement:
    "Mindestens 87 Prozent der Besucher finden die passende Fliese ohne fremde Hilfe.",
  kind: "zahlen",
  importance: "hoch",
  uncertainty: "hoch",
});
const glazeTrial = await op(toni, "experiment.start", {
  id: glazeIdea.num,
  playbook: "landingpage-test",
  assumptions: [glazeAssumption.id],
  dueOn: day(5),
});
// Complete first 2 tasks of this experiment so progress bar is visible
if (glazeTrial.tasks?.[0])
  await op(toni, "task.status", {
    id: glazeTrial.tasks[0].num,
    status: "done",
  });
if (glazeTrial.tasks?.[1])
  await op(toni, "task.status", {
    id: glazeTrial.tasks[1].num,
    status: "done",
  });
await op(toni, "evidence.add", {
  idea: glazeIdea.num,
  experiment: glazeTrial.experiment.id,
  assumption: glazeAssumption.id,
  kind: "zusage",
  text: "Die Werkstatt Knisterton hat 27 beschriftete Muster aus dem letzten Brand zurückgelegt und für Samstag den Fototisch reserviert.",
  value: "27 Probefliesen",
  verdict: "stuetzt",
  strength: "einsatz",
  sourceLabel: "Werkstatt Knisterton (Demodorf)",
});
await op(lea, "evidence.add", {
  idea: glazeIdea.num,
  experiment: glazeTrial.experiment.id,
  assumption: glazeAssumption.id,
  kind: "zahl",
  text: "In der offenen Werkstatt fanden 26 von 29 Gästen die passende Glasur ohne Hilfe. Drei suchten auf der falschen Regalseite.",
  value: "26 Treffer bei 29 Versuchen",
  verdict: "stuetzt",
  strength: "einsatz",
  sourceLabel: "Zählblatt am Glasurregal",
});
await op(mara, "evidence.add", {
  idea: glazeIdea.num,
  kind: "gespraech",
  text: "Beim Besuch im Chorraum interessierte sich die Gruppe für die Fotos der Fliesen. Eigene Muster hat sie keine.",
  verdict: "neutral",
  strength: "meinung",
  sourceLabel: "Chor Rollenkorb",
});

// Validierung #2: Choir rehearsal map (running bekannte-fragen, made overdue below!)
const choirIdea =
  seededIdeas["Probenkarte für Chöre beim Einstudieren neuer Partituren"];
const choirAssumption = await op(lea, "assumption.add", {
  idea: choirIdea.num,
  statement:
    "Chorleitungen können das Einsingen anhand markierter Takte planen, ohne alle Notenblätter einzusammeln.",
  kind: "wollen",
  importance: "hoch",
  uncertainty: "hoch",
});
const choirTrial = await op(lea, "experiment.start", {
  id: choirIdea.num,
  playbook: "bekannte-fragen",
  assumptions: [choirAssumption.id],
  dueOn: day(-2),
});
if (choirTrial.tasks?.[0])
  await op(lea, "task.status", { id: choirTrial.tasks[0].num, status: "done" });
await op(lea, "evidence.add", {
  idea: choirIdea.num,
  experiment: choirTrial.experiment.id,
  assumption: choirAssumption.id,
  kind: "gespraech",
  text: "Der Chor Summbogen hat 31 Stellen mitgebracht und die Liste bei der gemeinsamen Probe ausprobiert.",
  verdict: "stuetzt",
  strength: "einsatz",
  sourceLabel: "Chor Summbogen",
});
await op(claude, "evidence.add", {
  idea: choirIdea.num,
  kind: "wettbewerber",
  text: "Bei der Stellprobe verglich die Chorleitung eine Wandtafel mit der gedruckten Karte. Auf der Karte fand jede Stimme ihren nächsten Einsatz.",
  value: "31 Stellen auf der Karte",
  verdict: "stuetzt",
  strength: "meinung",
  sourceLabel: "Wettbewerbsrecherche claude-toni",
});

// Bauen ideas: mark decided + finished experiments
const shelfIdea = seededIdeas["Regalschilder für die Musterkisten"];
const shelfTrial = await op(toni, "experiment.start", {
  id: shelfIdea.num,
  playbook: "vorverkauf-pilot",
});
await op(toni, "experiment.conclude", {
  id: shelfTrial.experiment.id,
  result: "Die Werkstatt hat neun Regalschilder beim Aufräumen erprobt.",
  outcome: "bestanden",
  learning:
    "Die Fotos müssen groß genug sein, um matte und glänzende Glasuren vom Gang aus unterscheiden zu können.",
});
await op(toni, "evidence.add", {
  idea: shelfIdea.num,
  experiment: shelfTrial.experiment.id,
  kind: "zusage",
  text: "Das Ofenteam hat neun weitere Schilder für den nächsten Brand vorgemerkt.",
  value: "9 Regalschilder",
  verdict: "stuetzt",
  strength: "einsatz",
  sourceLabel: "Notiz vom Ofenteam",
});
await op(toni, "idea.decide", {
  id: shelfIdea.num,
  decision: "bauen",
  reason: "anderes",
  learning: "Pilot erfolgreich abgeschlossen, fest in Tonregal integriert.",
});

const relayIdea =
  seededIdeas["Übergabetafel für Requisiten während einer Bühnenvorstellung"];
await op(jonas, "idea.decide", {
  id: relayIdea.num,
  decision: "bauen",
  reason: "anderes",
  learning:
    "Die Crew braucht große Beschriftungen, die sie im blauen Bühnenlicht lesen kann.",
});

// Geparkt idea with full decision record
const sceneryIdea =
  seededIdeas["Faltkulissen für Gastspiele vor Ort ausleihen"];
await op(mara, "evidence.add", {
  idea: sceneryIdea.num,
  kind: "gespraech",
  text: "Die Gastspielorte haben Platz für Faltwände, verleihen sie aber nur an Gruppen im eigenen Spielkreis.",
  verdict: "widerspricht",
  strength: "einsatz",
  sourceLabel: "Rundgang durch die Funduskammer",
});
await op(mara, "idea.decide", {
  id: sceneryIdea.num,
  decision: "geparkt",
  reason: "vertrieb_zu_schwer",
  failedAssumption:
    "Die Tourneegruppe kann Kulissen direkt bei fremden Spielstätten leihen.",
  learning:
    "Die Wände bleiben im Haus, wenn kein Mitglied des örtlichen Spielkreises beim Aufbau dabei ist.",
  revisitTrigger: "Sobald ein Spielkreis den Kalender für Gastgruppen öffnet",
  revisitOn: day(45),
});

// Verworfen idea with failed experiment and full decision record
const bellIdea =
  seededIdeas["Reisegestell für Handglocken bei Gastspielen kleiner Ensembles"];
const bellTrial = await op(jonas, "experiment.start", {
  id: bellIdea.num,
  playbook: "anzeigen-preistest",
});
await op(jonas, "experiment.conclude", {
  id: bellTrial.experiment.id,
  result: "Der Aufbau dauerte mit dem Einsetzen der Querstrebe 18 Minuten.",
  outcome: "durchgefallen",
  learning:
    "Die Koffer dienen ohnehin als Ablage. Das Gestell braucht zusätzlich Platz im Kleinbus.",
});
await op(jonas, "evidence.add", {
  idea: bellIdea.num,
  experiment: bellTrial.experiment.id,
  kind: "zahl",
  text: "Das Gestell stand nach 18 Minuten. Die Koffer waren nach sieben Minuten ausgepackt.",
  value: "18 Min. Aufbau",
  verdict: "widerspricht",
  strength: "einsatz",
  sourceLabel: "Stoppuhr beim Aufbau",
});
await op(jonas, "idea.decide", {
  id: bellIdea.num,
  decision: "verworfen",
  reason: "zahlt_keiner",
  failedAssumption:
    "Alle Glocken in weniger als neun Minuten aufstellen und das Gestell in einem Koffer verstauen.",
  learning:
    "Die Scharniere bleiben an den Filzhüllen hängen. Das Ensemble nimmt lieber die Koffer mit.",
});

// Run sweep once so the overdue experiment creates its Inbox card for Lea
await op(toni, "sweep");

// Dates no operation can set: yesterday's leftovers and backlog expiry.
// Without a database URL (the seed test) they keep the dates the API gave.
if (process.env.DATABASE_URL) {
  const sql = new SQL(process.env.DATABASE_URL);
  await sql`update task set planned_on = current_date - 1 where num in ${sql([onboarding, interview, review])}`;
  const daysLeft = [1, 2, 4, 9, 13];
  for (const [i, num] of backlog.entries())
    await sql`update task set expires_at = now() + make_interval(days => ${daysLeft[i]}) where num = ${num}`;
  await sql.close();
} else console.log("No DATABASE_URL: kept the API's planned and expiry dates.");
// Key store collections (when ZACK_REQUEST_SECRET_KEY is configured on server).
try {
  await exists(
    op(mara, "key.create", {
      bundle: "farnquadrat-staging",
      purpose: "Staging-API und Probepult-Tokens für den Farnquadrat-Pilot",
      variables: ["STAGING_API_KEY", "CUE_TEST_TOKEN"],
      alwaysAsk: true,
    }),
  );
  await op(mara, "key.set", {
    bundle: "farnquadrat-staging",
    name: "STAGING_API_KEY",
    credential: "demo-farnquadrat-staging-key-not-real",
  });
  await op(mara, "key.set", {
    bundle: "farnquadrat-staging",
    name: "CUE_TEST_TOKEN",
    credential: "demo-farnquadrat-cue-token-not-real",
  });
  await exists(
    op(toni, "key.create", {
      bundle: "tonregal-ci",
      purpose: "Release-Signatur und Deploy-Benachrichtigungen",
      variables: ["DEPLOY_WEBHOOK_TOKEN"],
      alwaysAsk: false,
    }),
  );
  await op(toni, "key.set", {
    bundle: "tonregal-ci",
    name: "DEPLOY_WEBHOOK_TOKEN",
    credential: "demo-tonregal-webhook-not-real",
  });
} catch {
  // Key store requires ZACK_REQUEST_SECRET_KEY; skip cleanly when unset.
}

// Meetings: add a weekly sync with extracted proposals ready to review.
try {
  const meetingText = [
    "Toni: Flimmerhut möchte den Lichttest am Donnerstag durchspielen.",
    "Mara: Bitte stellt sicher, dass Lichtwechsel bis zur Freigabe nur am Probepult ankommen.",
    "Jonas: Ich bereite die Staging-Importlogs vor, damit Maras Ops-Agent direkt prüfen kann.",
    "Toni: Abgemacht. Der Lichttest am Donnerstag läuft ausschließlich über unser Probepult.",
  ].join("\n");
  const meeting = await op(toni, "meeting.add", {
    title: "Farnquadrat-Wochenrunde",
    project: "farnquadrat",
    text: meetingText,
  });
  if (meeting?.id) {
    // Wait briefly for the server's no-key fallback to move the meeting into state="agent".
    for (let attempt = 0; attempt < 20; attempt++) {
      const current = await op(toni, "meeting.get", { id: meeting.id });
      if (current.state === "agent") break;
      await Bun.sleep(150);
    }
    await op(claude, "meeting.submit", {
      id: meeting.id,
      project: "farnquadrat",
      decisions: [
        {
          text: "Lichttest am Donnerstag läuft ausschließlich über das Probepult.",
          evidence:
            "Der Lichttest am Donnerstag läuft ausschließlich über unser Probepult.",
        },
      ],
      open: [
        "Freigabefenster der Spielleitung für Freitagvormittag bestätigen.",
      ],
      tasks: [
        {
          title: "Pultsperre für Lichttest Flimmerhut prüfen",
          body: "Pilot-Schalter verifizieren und Dreizeiler an die Spielleitung schicken.",
          assignee: H.toni,
          project: "farnquadrat",
          dueOn: day(2),
          evidence:
            "Bitte stellt sicher, dass Lichtwechsel bis zur Freigabe nur am Probepult ankommen.",
        },
        {
          title: "Staging-Importlogs für ops-mara bereitstellen",
          body: "Fehlerzeile im Staging-Import für Maras Ops-Agent exportieren.",
          assignee: H.jonas,
          project: "farnquadrat",
          evidence:
            "Ich bereite die Staging-Importlogs vor, damit Maras Ops-Agent direkt prüfen kann.",
        },
      ],
    });
  }
} catch {
  // Optional if meetings area is off.
}

await seedPortfolio();

console.log(
  `Seeded ${projects.length} projects and ${created} tasks for ${Object.keys(names).length} people.`,
);
console.log(
  `claude-toni token: ${claudeToken}\ncodex-jonas token:   ${codexToken}`,
);
