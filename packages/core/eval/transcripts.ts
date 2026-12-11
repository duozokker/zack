/**
 * Fictional, messy German meeting transcripts for eval/ai-eval.ts, as a
 * speech-to-text service would deliver them: speaker labels, filler words,
 * corrections, things said in passing. Every company, person and customer is
 * made up. The 30- and 90-minute transcripts mix hand-written core segments
 * with generated small talk and off-topic discussion (seeded, reproducible).
 */

export type Gold = {
  id: string;
  /** All patterns must match the lower-cased title and body of one draft. */
  match: RegExp[];
  assignee?: string;
};
export type Transcript = {
  name: string;
  minutes: number;
  text: string;
  tasks: Gold[];
  /** Said, but not work to do: done, hypothetical, abandoned, logistics. */
  traps: Gold[];
  decisions: Gold[];
};

const five = `[00:00] Toni: So, guten Morgen, äh, ganz kurz heute, ich hab um zehn noch den Termin mit der Bank.
[00:06] Mara: Morgen. Ja passt.
[00:09] Jonas: Morgen.
[00:11] Toni: Okay, also, was liegt an. Mara, du zuerst?
[00:14] Mara: Ja, also, Töpferei Flockentakt, die haben gestern nochmal angerufen, die wollen das Angebot für die Erweiterung des Brennplans jetzt doch schriftlich, mit den drei Optionen. Ich schick das bis Donnerstag raus, das krieg ich hin.
[00:31] Toni: Super. Mit Wartungsvertrag drin?
[00:33] Mara: Ja, Wartung als Option C.
[00:36] Toni: Gut. Jonas?
[00:38] Jonas: Äh, ja, der Deploy gestern Abend ist durchgelaufen, Version 2.2 ist live, das war ja das große Ding. Ähm, was noch offen ist, dieser Login-Bug im Brennplan mit Safari, wo man nach dem Passwort-Reset rausfliegt. Den guck ich mir heute an und fix den.
[01:02] Toni: Ist das der, den Flockentakt gemeldet hat?
[01:04] Jonas: Genau, die Töpferei.
[01:06] Toni: Okay. Ähm, und wir hatten ja gesagt Release 2.3 am Zwölften.
[01:12] Jonas: Das wird knapp, ehrlich gesagt.
[01:14] Toni: Ja, dann, äh, schieben wir 2.3 auf den fünfzehnten Dezember. Lieber sauber.
[01:20] Mara: Montag der Fünfzehnte, oder?
[01:22] Toni: Genau, Montag, 15. Dezember. Das ist dann so.
[01:26] Jonas: Man könnte ja eigentlich auch mal einen Dark Mode für den Brennplan machen, fragen die Leute ab und zu.
[01:31] Toni: Ja, irgendwann mal, nicht jetzt.
[01:34] Toni: Ich wollte eigentlich noch die Domain zu dem anderen Anbieter umziehen, aber, nee, lassen wir, das bringt gerade nichts.
[01:41] Mara: Lea ist heute nicht da, oder?
[01:43] Toni: Nee, Lea ist beim Arzt. Ach so, und die Oktober-Rechnungen müssen noch an den Steuerberater, das macht Lea, wenn sie wieder da ist, hat sie mir gestern gesagt.
[01:52] Mara: Okay.
[01:54] Toni: Gut, dann war's das, danke euch.
[01:57] Jonas: Tschüss.`;

const fiveGold: Transcript = {
  name: "standup-5min",
  minutes: 5,
  text: five,
  tasks: [
    {
      id: "angebot-toepferei",
      match: [/angebot/, /töpferei|flockentakt|brennplan/],
      assignee: "mara",
    },
    {
      id: "login-bug",
      match: [/login|anmeld/, /safari|bug|fehler|passwort/],
      assignee: "jonas",
    },
    {
      id: "rechnungen-steuerberater",
      match: [/rechnung/, /steuerberat/],
      assignee: "lea",
    },
  ],
  traps: [
    { id: "dark-mode", match: [/dark ?mode|dunk/] },
    { id: "domain", match: [/domain/] },
    { id: "deploy-done", match: [/deploy|2\.2/] },
  ],
  decisions: [
    { id: "release-verschoben", match: [/2\.3/, /15\.|fünfzehn|15 /] },
  ],
};

const coreThirty = [
  `[00:00] Toni: So, sind alle drin? Lea, hörst du uns?
[00:04] Lea: Ja, ich hör euch, Bild kommt gleich.
[00:07] Toni: Gut. Wochenrunde, ich hab mal so grob die Punkte: Brennplan, Website-Relaunch, Flockentakt, Buchhaltung, und dann noch so Kleinkram.`,
  `[02:10] Toni: Okay, Brennplan. Jonas, wie sieht's aus?
[02:13] Jonas: Also, der Safari-Bug ist gefixt, das ist seit gestern draußen. Ähm, was jetzt noch ansteht ist die Export-Funktion, die sich Flockentakt gewünscht hat, also CSV-Export der Brennlisten. Das mach ich diese Woche, Ziel ist Freitag.
[02:30] Toni: Okay. Und die Ladezeiten auf der Übersichtsseite?
[02:33] Jonas: Ja, das ist so ein Ding, da müsste man eigentlich mal die Datenbankabfragen anschauen, aber das ist eher was fürs nächste Quartal.
[02:41] Toni: Ja, passt, nicht jetzt.`,
  `[05:02] Toni: Website-Relaunch. Mara, du hattest mit der Agentur gesprochen?
[05:06] Mara: Ja, also, die Agentur Kranich hat die Entwürfe geschickt, zwei Varianten. Ich find B besser. Wir müssten uns bis Mittwoch entscheiden, sonst rutscht deren Zeitplan.
[05:18] Toni: Ich hab mir die angeschaut. B, ja. Nehmen wir B.
[05:21] Lea: Ich auch B.
[05:22] Toni: Gut, dann ist das entschieden, Variante B. Mara, gibst du denen Bescheid?
[05:26] Mara: Mach ich, heute noch.
[05:28] Toni: Und die Texte für die Startseite, die schreib ich, äh, bis nächste Woche Dienstag.`,
  `[09:40] Toni: Töpferei Flockentakt. Mara?
[09:42] Mara: Das Angebot ist raus, letzte Woche Donnerstag. Die haben sich noch nicht gemeldet. Ich würd am Montag mal nachhaken, telefonisch.
[09:50] Toni: Ja, mach das.
[09:52] Mara: Und, ähm, die wollten noch eine Referenz, also einen anderen Kunden, mit dem sie mal telefonieren können.
[09:58] Toni: Da könnte man Kieselkrume fragen, oder?
[10:01] Mara: Ja, wer fragt Kieselkrume?
[10:03] Toni: Äh, das kann Jonas oder ich machen, wir haben beide Kontakt. Klären wir noch.`,
  `[14:15] Lea: Buchhaltung, kurz: die Oktober-Rechnungen sind beim Steuerberater, das ist erledigt. November mach ich dann Anfang Januar. Was noch fehlt, ist die Rechnung von dem Hosting-Anbieter, die ist irgendwie nicht im Postfach gelandet. Die muss ich im Hostingkonto runterladen.
[14:35] Toni: Kannst du das diese Woche?
[14:37] Lea: Ja, bis Freitag.
[14:39] Lea: Und, ach so, der Steuerberater hat gefragt, ob wir die Umsatzsteuer-Voranmeldung wieder quartalsweise machen wollen. Ich würd sagen ja.
[14:47] Toni: Ja, quartalsweise, so wie bisher.`,
  `[18:20] Toni: Dann Kleinkram. Die Kaffeemaschine, äh, nee, Spaß. Also, das SSL-Zertifikat von der alten Demo-Seite läuft am 20. ab. Jonas, kannst du das verlängern oder die Seite abschalten?
[18:31] Jonas: Abschalten. Die braucht keiner mehr.
[18:33] Toni: Okay, dann schalt die ab, bis zum Zwanzigsten.
[18:36] Jonas: Ja.
[18:38] Mara: Und wir wollten doch noch das Team-Event planen, also Weihnachtsessen.
[18:41] Toni: Ach ja. Am, äh, am 18.?
[18:43] Lea: 18. kann ich nicht. 19.?
[18:45] Toni: Gut, 19. Dezember. Mara, reservierst du was?
[18:48] Mara: Ja, ich reservier was, für vier.
[18:50] Toni: Fünf, mein Bruder kommt vielleicht mit. Nee, Quatsch, vier.`,
  `[24:30] Toni: Ach, und noch eins, das hab ich vergessen: Wir brauchen für den Brennplan bis Ende des Monats eine Datenschutz-Folgenabschätzung, das hat Flockentakt als Bedingung genannt. Das mach ich, ich setz mich mit dem Datenschutzberater zusammen.
[24:44] Jonas: Brauchst du von mir was?
[24:46] Toni: Ja, die Liste der Unterauftragsverarbeiter, also welche Dienste wir nutzen. Schick mir die bis Mittwoch.
[24:52] Jonas: Okay.`,
  `[28:30] Toni: Gut, dann haben wir alles. Danke euch.
[28:33] Mara: Danke, bis später.`,
];

const thirtyTasks: Gold[] = [
  { id: "csv-export", match: [/export|csv/], assignee: "jonas" },
  {
    id: "agentur-bescheid",
    match: [/agentur|kranich|variante/],
    assignee: "mara",
  },
  {
    id: "startseite-texte",
    match: [/text/, /startseite|website/],
    assignee: "toni",
  },
  {
    id: "toepferei-nachhaken",
    match: [/töpferei|flockentakt|nachhak|nachfass/],
    assignee: "mara",
  },
  { id: "hosting-rechnung", match: [/rechnung/, /hosting/], assignee: "lea" },
  { id: "demo-abschalten", match: [/demo/], assignee: "jonas" },
  {
    id: "restaurant",
    match: [/reservier|weihnacht|essen|team-?event/],
    assignee: "mara",
  },
  { id: "dsfa", match: [/datenschutz|folgenabsch|dsfa/], assignee: "toni" },
  {
    id: "unterauftrag-liste",
    match: [/unterauftrag|dienste|subprocessor/],
    assignee: "jonas",
  },
  { id: "referenz-kieselkrume", match: [/referenz|kieselkrume/] },
];
const thirtyTraps: Gold[] = [
  { id: "safari-done", match: [/safari/] },
  { id: "ladezeiten", match: [/ladezeit|datenbankabfrag/] },
  { id: "oktober-done", match: [/oktober/] },
  { id: "kaffee", match: [/kaffee/] },
];
const thirtyDecisions: Gold[] = [
  { id: "variante-b", match: [/variante b|entwurf b|\bb\b/] },
  { id: "ust-quartal", match: [/quartal/] },
  { id: "weihnachtsessen-19", match: [/19/] },
];

const extraNinety = [
  `[31:00] Toni: Gut, zweiter Teil, Planung Q1. Ich hab mir gedacht, wir machen im ersten Quartal drei Sachen: Brennplan-App für Android, die Preiserhöhung bei den Wartungsverträgen und einen zweiten Entwickler einstellen.
[31:20] Jonas: Android, äh, nativ oder als Web-App?
[31:23] Toni: Erstmal als Web-App, PWA. Nativ lohnt sich noch nicht.
[31:28] Jonas: Okay, dann schreib ich bis Mitte Januar ein kurzes Konzept, was da rein muss.`,
  `[38:10] Toni: Preiserhöhung. Lea, du hattest die Zahlen?
[38:13] Lea: Ja, also wir sind seit drei Jahren nicht erhöht. Ich würd sagen acht Prozent. Die Kunden müssen drei Monate vorher informiert werden, also wenn wir zum ersten April erhöhen wollen, müssen die Briefe bis Ende Dezember raus.
[38:30] Toni: Acht Prozent, erster April. Machen wir so. Lea, schreibst du den Brief-Entwurf?
[38:35] Lea: Ja, bis nächsten Freitag.
[38:37] Mara: Und ich geh dann die Kundenliste durch, wer überhaupt einen Wartungsvertrag hat. Da sind ein paar Altverträge dabei, wo ich nicht sicher bin.`,
  `[47:50] Toni: Stellenausschreibung. Ich will, dass die im Januar online geht. Wer schreibt die?
[47:55] Jonas: Ich kann die technischen Anforderungen zusammenschreiben.
[47:58] Toni: Gut, Jonas die Anforderungen bis zum zehnten Januar, und ich mach den Rest und stell sie online.
[48:05] Mara: Sollen wir da wieder über die Jobbörse gehen oder LinkedIn?
[48:08] Toni: Beides, wie letztes Mal. Ach nee, warte, die Jobbörse hat letztes Mal gar nichts gebracht. Nur LinkedIn.`,
  `[58:40] Lea: Noch was zur Buchhaltung: Die Bank hat die Kontoauszüge-Schnittstelle umgestellt, unser Import ins Buchhaltungsprogramm geht seit letzter Woche nicht mehr. Ich hab da ein Ticket bei der Bank aufgemacht.
[58:55] Toni: Und bis dahin?
[58:57] Lea: Bis dahin lad ich die Auszüge als PDF runter und tipp sie, naja, halt manuell. Das ist nervig, aber geht.
[59:04] Toni: Kann da nicht ein Agent ran? Der hat doch Zugriff aufs Banking im Browser.
[59:08] Lea: Ja, könnte man probieren. Leg mal eine Aufgabe an, dass ein Agent die Dezember-Auszüge aus dem Bankportal zieht und ablegt.
[59:15] Toni: Mach ich nachher.`,
  `[71:20] Mara: Kurz noch, Flockentakt hat eben gemailt, während wir hier sitzen: die wollen einen Termin für eine Live-Demo, nächste Woche Dienstag oder Mittwoch.
[71:30] Toni: Mittwoch passt mir. Jonas, kannst du die Demo machen?
[71:33] Jonas: Mittwoch Vormittag ja.
[71:35] Toni: Gut, Mara, sag denen Mittwoch zehn Uhr zu. Jonas macht die Demo, ich bin dabei.
[71:41] Mara: Mach ich.
[71:43] Jonas: Dann bereite ich bis Dienstag eine Demo-Umgebung mit Testdaten vor, nicht dass wir da echte Kundendaten zeigen.`,
  `[84:00] Toni: Okay, ich glaub, wir sind durch. Wer schreibt das Protokoll? Ach, das macht ja jetzt Zack. Gut. Danke euch, schönes Wochenende schon mal.
[84:10] Lea: Ciao.`,
];
const ninetyTasks: Gold[] = [
  ...thirtyTasks,
  { id: "pwa-konzept", match: [/konzept|pwa|android|app/], assignee: "jonas" },
  { id: "brief-preiserhoehung", match: [/brief|preiserh/], assignee: "lea" },
  {
    id: "kundenliste-wartung",
    match: [/kundenliste|wartungsvertr|altvertr/],
    assignee: "mara",
  },
  {
    id: "anforderungen-stelle",
    match: [/anforderung|stellen|ausschreib/],
    assignee: "jonas",
  },
  {
    id: "stelle-online",
    match: [/stellen|ausschreib|linkedin/],
    assignee: "toni",
  },
  { id: "kontoauszuege-agent", match: [/kontoausz|bankportal|auszüge/] },
  {
    id: "demo-zusagen",
    match: [/zusag|termin|mittwoch/, /töpferei|demo|flockentakt/],
    assignee: "mara",
  },
  {
    id: "demo-umgebung",
    match: [/demo-?umgebung|testdaten/],
    assignee: "jonas",
  },
];
const ninetyTraps: Gold[] = [
  ...thirtyTraps,
  { id: "jobboerse", match: [/jobbörse/] },
  { id: "protokoll", match: [/protokoll/] },
];
const ninetyDecisions: Gold[] = [
  ...thirtyDecisions,
  { id: "acht-prozent", match: [/8|acht/, /prozent|%/] },
  { id: "nur-linkedin", match: [/linkedin/] },
  { id: "pwa", match: [/pwa|web-app/] },
];

// Seeded pseudo-random filler: small talk, tangents, half-sentences.
function rng(seed: number) {
  return () => {
    seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
    return seed / 2_147_483_648;
  };
}
const speakers = ["Toni", "Mara", "Jonas", "Lea"];
const filler = [
  "Ja, genau, also, das hatten wir ja letztes Mal auch schon so ein bisschen besprochen, ne.",
  "Ähm, Moment, ich hab gerade, warte, mein Ton war weg, jetzt geht's wieder.",
  "Hast du das Spiel gestern gesehen? Unglaublich, in der Nachspielzeit noch.",
  "Die CI ist übrigens wieder total langsam, zwanzig Minuten für einen Build, aber das ist halt so.",
  "Also ich find, das Wetter ist gerade echt deprimierend, jeden Tag grau.",
  "Ja, nee, das muss man sich mal in Ruhe anschauen, das kann man jetzt nicht so übers Knie brechen.",
  "Ich hab übrigens neulich so einen Artikel gelesen über KI-Agenten in der Buchhaltung, total spannend, aber auch gruselig irgendwie.",
  "Mhm. Ja. Okay.",
  "Wobei, wenn ich so drüber nachdenk, so schlimm ist es auch nicht.",
  "Die neue Kaffeemaschine macht übrigens einen super Cappuccino, falls das noch keiner probiert hat.",
  "Kannst du nochmal deinen Bildschirm teilen? Ah, jetzt seh ich's.",
  "Ja, das war damals bei dem anderen Projekt auch so, da haben wir drei Wochen dran rumgedoktert.",
  "Wie heißt nochmal dieser Typ von der Agentur, mit dem Bart? Egal.",
  "Ich muss gleich um halb noch kurz mein Kind abholen, nur damit ihr Bescheid wisst.",
  "Ähm, ja, also, prinzipiell bin ich da offen, aber, naja, mal schauen.",
  "Das Update von dem Editor hat bei mir übrigens alle Einstellungen zerschossen, ich hab den halben Vormittag gebraucht.",
  "Ja klar, das ist logisch, hab ich auch so verstanden.",
  "Wir sollten mal irgendwann ein Offsite machen, so am See oder so, aber das ist ja eher was für den Sommer.",
  "Ich hab das Gefühl, die Leute lesen die Release Notes eh nicht.",
  "Sorry, da war gerade ein Paketbote an der Tür.",
  "Ich mein, theoretisch könnte man das auch komplett neu bauen, aber praktisch macht das keiner.",
  "Wie lief eigentlich das Gespräch mit dem Vermieter wegen dem Büro? Ach so, ist noch offen, okay.",
  "Ja, und dann hat der mir erzählt, dass die ihre ganze IT an so einen Dienstleister ausgelagert haben, und jetzt geht gar nichts mehr.",
  "Nee, das stimmt so nicht ganz, das war anders, aber ist auch egal jetzt.",
];
function chatter(seed: number, minutesFrom: number, minutesTo: number) {
  const next = rng(seed);
  const lines: string[] = [];
  let seconds = minutesFrom * 60;
  while (seconds < minutesTo * 60) {
    const speaker = speakers[Math.floor(next() * speakers.length)];
    const parts = 1 + Math.floor(next() * 3);
    const said = Array.from(
      { length: parts },
      () => filler[Math.floor(next() * filler.length)],
    ).join(" ");
    const mm = String(Math.floor(seconds / 60)).padStart(2, "0");
    const ss = String(seconds % 60).padStart(2, "0");
    lines.push(`[${mm}:${ss}] ${speaker}: ${said}`);
    seconds += 6 + Math.floor(next() * 11);
  }
  return lines.join("\n");
}
function stamp(segment: string) {
  return Number(/^\[(\d+):/u.exec(segment)?.[1] ?? 0);
}
function weave(segments: string[], end: number, seed: number) {
  const parts: string[] = [];
  for (const [index, segment] of segments.entries()) {
    parts.push(segment);
    const from = stamp(segment) + 2;
    const to = index + 1 < segments.length ? stamp(segments[index + 1]) : end;
    if (to > from) parts.push(chatter(seed + index, from, to));
  }
  return parts.join("\n");
}

export const transcripts: Transcript[] = [
  fiveGold,
  {
    name: "wochenrunde-30min",
    minutes: 30,
    text: weave(coreThirty, 29, 7),
    tasks: thirtyTasks,
    traps: thirtyTraps,
    decisions: thirtyDecisions,
  },
  {
    name: "planung-90min",
    minutes: 90,
    text: weave([...coreThirty.slice(0, -1), ...extraNinety], 85, 11),
    tasks: ninetyTasks,
    traps: ninetyTraps,
    decisions: ninetyDecisions,
  },
];

export const catalog = {
  projects: [
    {
      slug: "brennplan",
      name: "Brennplan",
      tier: "produkt" as const,
      focus: "produkt" as const,
      statusText: "Version 2.2 live, 2.3 in Arbeit.",
    },
    {
      slug: "website",
      name: "Website-Relaunch",
      tier: "firma" as const,
      focus: null,
      statusText: null,
    },
    {
      slug: "flockentakt",
      name: "Töpferei Flockentakt",
      tier: "beratung" as const,
      focus: null,
      statusText: "Angebot in Arbeit.",
    },
    {
      slug: "intern",
      name: "Intern",
      tier: "firma" as const,
      focus: null,
      statusText: null,
    },
  ],
  actors: [
    { handle: "toni", name: "Toni Hartwig", kind: "human" as const },
    { handle: "mara", name: "Mara Lindqvist", kind: "human" as const },
    { handle: "jonas", name: "Jonas Weber", kind: "human" as const },
    { handle: "lea", name: "Lea Sommer", kind: "human" as const },
    {
      handle: "buchhaltung-agent",
      name: "Buchhaltungs-Agent",
      kind: "agent" as const,
    },
  ],
  openTasks: [
    { num: 102, title: "Steuerberater: Umsatzsteuer-Voranmeldung Q4" },
    { num: 103, title: "Offsite im Sommer planen" },
  ],
  recentDoneTasks: [
    { num: 95, title: "Release 2.1 des Brennplans ausrollen" },
    { num: 96, title: "Datenschutzerklärung der Website aktualisieren" },
  ],
};
