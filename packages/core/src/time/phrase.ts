/**
 * Reads a plain time phrase ("2h gestern Angebot", "9 bis 11 Daily",
 * "seit 9:30 Review", "2h yesterday proposal") into its time parts and the
 * words that remain. Pure and browser-safe: the operation `time.phrase`
 * resolves the remaining words to a project and task, and the web capture
 * imports this module directly (`@zack/core/phrase`). The words of each
 * language live in `phraseWords`; the grammar is shared.
 */
export type TimePhrase = {
  /** Local date the phrase names, or the reference day. */
  day: string;
  /** True when the phrase named a day itself. */
  dayNamed: boolean;
  /** Local wall-clock start "HH:MM". */
  start?: string;
  /** Local wall-clock end "HH:MM". */
  end?: string;
  seconds?: number;
  /** "seit 9" / "ab 9": a start without an end. */
  since: boolean;
  billable?: boolean;
  task?: number;
  project?: string;
  /** What is left once the time words are gone. */
  text: string;
  /** A day or clock typed as one that does not exist ("31.2.", "14:75"). */
  invalid?: { kind: "day" | "time"; text: string };
};

/** The words one language uses for days, times and durations. */
export type PhraseWords = {
  /** Monday first. */
  weekdays: string[];
  /** Monday first; matched with a trailing dot or after `last`/`on`. */
  shortDays: string[];
  /** Day words and their offset from today, longest phrases first. */
  relativeDays: Record<string, number>;
  /** "letzten Montag": the weekday before today even when today is one. */
  last: string[];
  /** "am Montag", "am 3.12.". */
  on: string[];
  /** "von 9 bis 11". */
  from: string[];
  to: string[];
  /** "seit 9": a start that runs on. */
  since: string[];
  /** "um 9": a start time. */
  at: string[];
  /** "9 Uhr". */
  oclock: string[];
  hour: string[];
  minute: string[];
  billable: string[];
  notBillable: string[];
  /** Spelled-out counts before an hour word: "zwei Stunden". */
  numerals: Record<string, number>;
  /** Whole phrases for common fractions, checked in order. */
  fractions: [pattern: string, seconds: number][];
  /** Words left dangling at either end once the time words are gone. */
  fillers: string[];
};

export const phraseWords = {
  de: {
    weekdays: [
      "montag",
      "dienstag",
      "mittwoch",
      "donnerstag",
      "freitag",
      "samstag",
      "sonntag",
    ],
    shortDays: ["mo", "di", "mi", "do", "fr", "sa", "so"],
    relativeDays: { vorgestern: -2, gestern: -1, heute: 0, morgen: 1 },
    last: ["letzten", "letzte", "vergangenen"],
    on: ["am"],
    from: ["von"],
    to: ["bis"],
    since: ["seit", "ab"],
    at: ["um"],
    oclock: ["uhr"],
    hour: ["h", "std\\.?", "stunden?", "stunde"],
    minute: ["m", "min\\.?", "minuten?", "minute"],
    billable: ["abrechenbar"],
    notBillable: ["nicht abrechenbar"],
    numerals: {
      ein: 1,
      eine: 1,
      einer: 1,
      einen: 1,
      zwei: 2,
      drei: 3,
      vier: 4,
      fünf: 5,
      fuenf: 5,
      sechs: 6,
      sieben: 7,
      acht: 8,
      neun: 9,
      zehn: 10,
    },
    fractions: [
      [
        "(?:(?:eine|einer)\\s+)?(?:dreiviertel|drei\\s+viertel)\\s*stunde",
        2700,
      ],
      ["(?:(?:eine|einer)\\s+)?halbe\\s*stunde", 1800],
      ["(?:(?:eine|einer)\\s+)?viertel\\s*stunde", 900],
      ["(?:anderthalb|eineinhalb)\\s+stunden", 5400],
    ],
    fillers: ["für", "fuer", "an", "am", "auf", "bei", "im", "zu", "mit"],
  },
  en: {
    weekdays: [
      "monday",
      "tuesday",
      "wednesday",
      "thursday",
      "friday",
      "saturday",
      "sunday",
    ],
    shortDays: ["mon", "tue", "wed", "thu", "fri", "sat", "sun"],
    relativeDays: {
      "day before yesterday": -2,
      yesterday: -1,
      today: 0,
      tomorrow: 1,
    },
    last: ["last", "past"],
    on: ["on"],
    from: ["from"],
    to: ["to", "until", "till"],
    since: ["since"],
    at: ["at"],
    oclock: ["o'clock"],
    hour: ["h", "hrs?", "hours?"],
    minute: ["m", "mins?", "minutes?"],
    billable: ["billable"],
    notBillable: ["not billable", "non-billable"],
    numerals: {
      a: 1,
      an: 1,
      one: 1,
      two: 2,
      three: 3,
      four: 4,
      five: 5,
      six: 6,
      seven: 7,
      eight: 8,
      nine: 9,
      ten: 10,
    },
    fractions: [
      ["three\\s+quarters\\s+of\\s+an\\s+hour", 2700],
      [
        "(?:an\\s+hour\\s+and\\s+a\\s+half|one\\s+and\\s+a\\s+half\\s+hours)",
        5400,
      ],
      ["half\\s+an\\s+hour", 1800],
      ["(?:a\\s+)?quarter\\s+(?:of\\s+an\\s+)?hour", 900],
    ],
    fillers: ["for", "on", "at", "with", "in"],
  },
} satisfies Record<string, PhraseWords>;

export type PhraseLanguage = keyof typeof phraseWords;

const clock = String.raw`(\d{1,2})(?:[:.](\d{2}))?`;
const B = String.raw`(?<![\p{L}\d])`;
const E = String.raw`(?![\p{L}\d])`;
const any = (words: string[]) => `(?:${words.join("|")})`;
/** Multi-word phrases may be typed with any spacing. */
const loose = (words: string[]) =>
  [...words]
    .sort((a, b) => b.length - a.length)
    .map((word) => word.replace(/ /g, "\\s+"));

const plus = (day: string, days: number) =>
  new Date(Date.parse(day) + days * 86400000).toISOString().slice(0, 10);
const isoWeekday = (day: string) => new Date(day).getUTCDay() || 7;
const hm = (hours: number, minutes = 0) =>
  hours > 24 || minutes > 59 || (hours === 24 && minutes > 0)
    ? undefined
    : `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}`;

function cut(state: { text: string }, pattern: RegExp) {
  const match = pattern.exec(state.text);
  if (match)
    state.text = `${state.text.slice(0, match.index)} ${state.text.slice(match.index + match[0].length)}`;
  return match;
}

/**
 * Reads a phrase in the given language, or in whichever language understands
 * more of it: the capture field takes German and English alike.
 */
export function parseTimePhrase(
  input: string,
  today: string,
  language?: PhraseLanguage,
): TimePhrase {
  if (language) return read(input, today, language);
  return (Object.keys(phraseWords) as PhraseLanguage[])
    .map((each) => read(input, today, each))
    .reduce((best, next) =>
      next.text.length < best.text.length ? next : best,
    );
}

const realDay = (day: string) =>
  Number.isFinite(Date.parse(day)) &&
  new Date(Date.parse(day)).toISOString().slice(0, 10) === day;

function read(input: string, today: string, language: PhraseLanguage) {
  const w: PhraseWords = phraseWords[language];
  const hourWord = any(w.hour);
  const minuteWord = any(w.minute);
  const oclock = `(?:\\s*${any(w.oclock)})?`;
  const state = { text: ` ${input.replace(/\s+/g, " ").trim()} ` };
  const result: TimePhrase = {
    day: today,
    dayNamed: false,
    since: false,
    text: "",
  };

  const task = cut(state, new RegExp(`${B}z-?(\\d{1,7})${E}`, "iu"));
  if (task) result.task = Number(task[1]);
  const project = cut(state, /(?:^|\s)#([a-z0-9][a-z0-9-]*)/i);
  if (project) result.project = project[1].toLowerCase();

  if (cut(state, new RegExp(`${B}${any(loose(w.notBillable))}${E}`, "iu")))
    result.billable = false;
  else if (cut(state, new RegExp(`${B}${any(loose(w.billable))}${E}`, "iu")))
    result.billable = true;

  // Dates: 3.12., 03.12.2026, 2026-12-03.
  const isoDate = cut(state, /(?:^|\s)(\d{4})-(\d{2})-(\d{2})(?=\s)/);
  const dotted = isoDate
    ? null
    : cut(
        state,
        new RegExp(
          `${B}(?:${any(w.on)}\\s+)?(\\d{1,2})\\.(\\d{1,2})\\.(\\d{2,4})?(?=\\s)`,
          "iu",
        ),
      );
  if (isoDate) {
    const day = `${isoDate[1]}-${isoDate[2]}-${isoDate[3]}`;
    if (realDay(day)) {
      result.day = day;
      result.dayNamed = true;
    } else result.invalid = { kind: "day", text: day };
  } else if (dotted) {
    const year = dotted[3]
      ? Number(dotted[3].length === 2 ? `20${dotted[3]}` : dotted[3])
      : Number(today.slice(0, 4));
    let day = `${year}-${dotted[2].padStart(2, "0")}-${dotted[1].padStart(2, "0")}`;
    // "3.1." in December means the coming January only if a year is given.
    if (!dotted[3] && day > today) day = `${year - 1}${day.slice(4)}`;
    if (realDay(day)) {
      result.day = day;
      result.dayNamed = true;
    } else
      result.invalid = {
        kind: "day",
        text: `${dotted[1]}.${dotted[2]}.${dotted[3] ?? ""}`,
      };
  } else {
    const relative = cut(
      state,
      new RegExp(
        `${B}(${loose(Object.keys(w.relativeDays)).join("|")})${E}`,
        "iu",
      ),
    );
    if (relative) {
      const key = relative[1].toLowerCase().replace(/\s+/g, " ");
      result.day = plus(today, w.relativeDays[key] ?? 0);
      result.dayNamed = true;
    } else {
      const named = cut(
        state,
        new RegExp(
          `${B}(?:(${w.last.join("|")})\\s+|${any(w.on)}\\s+)?(${w.weekdays.join("|")}|(?:${w.shortDays.join("|")})\\.)${E}`,
          "iu",
        ),
      );
      const short = named
        ? null
        : cut(
            state,
            new RegExp(
              `${B}${any([...w.last, ...w.on])}\\s+(${w.shortDays.join("|")})${E}`,
              "iu",
            ),
          );
      const word = (named?.[2] ?? short?.[1])?.toLowerCase().replace(".", "");
      if (word) {
        const index =
          w.weekdays.indexOf(word) + 1 || w.shortDays.indexOf(word) + 1;
        let back = (isoWeekday(today) - index + 7) % 7;
        if (back === 0 && named?.[1]) back = 7;
        result.day = plus(today, -back);
        result.dayNamed = true;
      }
    }
  }

  // Intervals: "9 bis 11", "von 9:30 bis 11 Uhr", "14-16", "9.15–10.45".
  const interval = cut(
    state,
    new RegExp(
      `${B}(?:${any(w.from)}\\s+)?${clock}${oclock}\\s*(?:${any(w.to)}|-|–)\\s*${clock}${oclock}${E}`,
      "iu",
    ),
  );
  if (interval) {
    const start = hm(Number(interval[1]), Number(interval[2] ?? 0));
    const end = hm(Number(interval[3]), Number(interval[4] ?? 0));
    if (start && end) {
      result.start = start;
      result.end = end;
    } else
      result.invalid = {
        kind: "time",
        text: start
          ? `${interval[3]}${interval[4] ? `:${interval[4]}` : ""}`
          : `${interval[1]}${interval[2] ? `:${interval[2]}` : ""}`,
      };
  } else {
    const since = cut(
      state,
      new RegExp(
        `${B}(${[...w.since, ...w.at].join("|")})\\s+${clock}${oclock}${E}`,
        "iu",
      ),
    );
    const start = since && hm(Number(since[2]), Number(since[3] ?? 0));
    if (since && start) {
      result.start = start;
      result.since = !w.at.includes(since[1].toLowerCase());
    } else if (since)
      result.invalid = {
        kind: "time",
        text: `${since[2]}${since[3] ? `:${since[3]}` : ""}`,
      };
  }

  // Durations: 2h, 1,5 Std, 90 min, 1h30, 1:30, eine halbe Stunde.
  const words: [RegExp, (m: RegExpExecArray) => number][] = [
    [
      new RegExp(
        `${B}(\\d+)\\s*${hourWord}\\s*(\\d+)\\s*(?:${minuteWord})?${E}`,
        "iu",
      ),
      (m) => Number(m[1]) * 3600 + Number(m[2]) * 60,
    ],
    [
      new RegExp(`${B}(\\d+(?:[.,]\\d+)?)\\s*${hourWord}${E}`, "iu"),
      (m) => Math.round(Number(m[1].replace(",", ".")) * 3600),
    ],
    [
      new RegExp(`${B}(\\d+)\\s*${minuteWord}${E}`, "iu"),
      (m) => Number(m[1]) * 60,
    ],
    [
      new RegExp(`${B}(\\d{1,2}):([0-5]\\d)(?:\\s*${hourWord})?${E}`, "iu"),
      (m) => Number(m[1]) * 3600 + Number(m[2]) * 60,
    ],
    ...w.fractions.map(([pattern, seconds]): [RegExp, () => number] => [
      new RegExp(`${B}${pattern}${E}`, "iu"),
      () => seconds,
    ]),
    [
      new RegExp(
        `${B}(${Object.keys(w.numerals).join("|")})\\s+${hourWord}${E}`,
        "iu",
      ),
      (m) => (w.numerals[m[1].toLowerCase()] ?? 1) * 3600,
    ],
  ];
  for (const [pattern, seconds] of words) {
    const match = cut(state, pattern);
    if (match) {
      result.seconds = seconds(match);
      break;
    }
  }

  const filler = w.fillers.join("|");
  result.text = state.text
    .replace(/\s+/g, " ")
    .trim()
    .replace(new RegExp(`^(?:(?:${filler})\\s+)+`, "iu"), "")
    .replace(new RegExp(`\\s+(?:${filler})$`, "iu"), "")
    .replace(/^[,;:–-]\s*|\s*[,;:–-]$/g, "")
    .trim();
  return result;
}

/** Lower-case and fold umlauts so "Lösung" matches "loesung" and "losung". */
export function fold(text: string) {
  return text
    .toLowerCase()
    .replace(/ä/g, "a")
    .replace(/ö/g, "o")
    .replace(/ü/g, "u")
    .replace(/ß/g, "ss")
    .replace(/ae/g, "a")
    .replace(/oe/g, "o")
    .replace(/ue/g, "u")
    .normalize("NFKD")
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}
export const tokens = (text: string) =>
  fold(text)
    .split(" ")
    .filter((word) => word.length > 1);
