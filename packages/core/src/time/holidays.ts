import { z } from "zod";
import { plusDays, weekday } from "./calendar.ts";

export const GERMAN_STATES = [
  "BW",
  "BY",
  "BE",
  "BB",
  "HB",
  "HH",
  "HE",
  "MV",
  "NI",
  "NW",
  "RP",
  "SL",
  "SN",
  "ST",
  "SH",
  "TH",
] as const;

export type GermanState = (typeof GERMAN_STATES)[number];

export const GERMAN_STATE_NAMES: Record<GermanState, string> = {
  BW: "Baden-Württemberg",
  BY: "Bayern",
  BE: "Berlin",
  BB: "Brandenburg",
  HB: "Bremen",
  HH: "Hamburg",
  HE: "Hessen",
  MV: "Mecklenburg-Vorpommern",
  NI: "Niedersachsen",
  NW: "Nordrhein-Westfalen",
  RP: "Rheinland-Pfalz",
  SL: "Saarland",
  SN: "Sachsen",
  ST: "Sachsen-Anhalt",
  SH: "Schleswig-Holstein",
  TH: "Thüringen",
};

export const germanState = z
  .enum(GERMAN_STATES)
  .describe(
    "German federal state code (BW, BY, BE, BB, HB, HH, HE, MV, NI, NW, RP, SL, SN, ST, SH, TH).",
  );

export type PublicHoliday = {
  date: string;
  name: string;
};

/** Anonymous Gregorian Easter Sunday algorithm (Meeus/Jones/Butcher). */
export function easterSunday(year: number): string {
  const a = year % 19;
  const b = Math.floor(year / 100);
  const c = year % 100;
  const d = Math.floor(b / 4);
  const e = b % 4;
  const f = Math.floor((b + 8) / 25);
  const g = Math.floor((b - f + 1) / 3);
  const h = (19 * a + b - d - g + 15) % 30;
  const i = Math.floor(c / 4);
  const k = c % 4;
  const l = (32 + 2 * e + 2 * i - h - k) % 7;
  const m = Math.floor((a + 11 * h + 22 * l) / 451);
  const month = Math.floor((h + l - 7 * m + 114) / 31);
  const day = ((h + l - 7 * m + 114) % 31) + 1;
  return `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
}

/** Buß- und Bettag: Wednesday before November 23 (Nov 16..22). */
function bussUndBettag(year: number): string {
  const nov22 = `${String(year).padStart(4, "0")}-11-22`;
  const dow = weekday(nov22); // 1=Mon .. 7=Sun; 3=Wed
  const offset = (dow - 3 + 7) % 7;
  return plusDays(nov22, -offset);
}

const EPIPHANY = new Set<GermanState>(["BW", "BY", "ST"]);
const CORPUS_CHRISTI = new Set<GermanState>([
  "BW",
  "BY",
  "HE",
  "NW",
  "RP",
  "SL",
]);
const REFORMATION = new Set<GermanState>([
  "BB",
  "HB",
  "HH",
  "MV",
  "NI",
  "SN",
  "ST",
  "SH",
  "TH",
]);
const ALL_SAINTS = new Set<GermanState>(["BW", "BY", "NW", "RP", "SL"]);

export function isGermanState(
  value: string | null | undefined,
): value is GermanState {
  return Boolean(value && (GERMAN_STATES as readonly string[]).includes(value));
}

export function normalizeState(
  personState: string | null | undefined,
  workspaceState: string | null | undefined,
): GermanState {
  if (isGermanState(personState)) return personState;
  if (isGermanState(workspaceState)) return workspaceState;
  return "BE";
}

/** Return statutory public holidays for a German federal state in a given year. */
export function holidaysForYear(
  year: number,
  state: GermanState,
): PublicHoliday[] {
  const y = String(year).padStart(4, "0");
  const easter = easterSunday(year);
  const list: PublicHoliday[] = [
    { date: `${y}-01-01`, name: "Neujahr" },
    { date: plusDays(easter, -2), name: "Karfreitag" },
    { date: plusDays(easter, 1), name: "Ostermontag" },
    { date: `${y}-05-01`, name: "Tag der Arbeit" },
    { date: plusDays(easter, 39), name: "Christi Himmelfahrt" },
    { date: plusDays(easter, 50), name: "Pfingstmontag" },
    { date: `${y}-10-03`, name: "Tag der Deutschen Einheit" },
    { date: `${y}-12-25`, name: "1. Weihnachtstag" },
    { date: `${y}-12-26`, name: "2. Weihnachtstag" },
  ];

  if (EPIPHANY.has(state)) {
    list.push({ date: `${y}-01-06`, name: "Heilige Drei Könige" });
  }
  if (state === "BE" || (state === "MV" && year >= 2023)) {
    list.push({ date: `${y}-03-08`, name: "Internationaler Frauentag" });
  }
  if (state === "BB") {
    list.push({ date: easter, name: "Ostersonntag" });
    list.push({ date: plusDays(easter, 49), name: "Pfingstsonntag" });
  }
  if (state === "BE" && year === 2025) {
    list.push({
      date: "2025-05-08",
      name: "80. Jahrestag der Befreiung",
    });
  }
  if (CORPUS_CHRISTI.has(state)) {
    list.push({ date: plusDays(easter, 60), name: "Fronleichnam" });
  }
  if (state === "SL") {
    list.push({ date: `${y}-08-15`, name: "Mariä Himmelfahrt" });
  }
  if (state === "TH" && year >= 2019) {
    list.push({ date: `${y}-09-20`, name: "Weltkindertag" });
  }
  if (REFORMATION.has(state) || year === 2017) {
    list.push({ date: `${y}-10-31`, name: "Reformationstag" });
  }
  if (ALL_SAINTS.has(state)) {
    list.push({ date: `${y}-11-01`, name: "Allerheiligen" });
  }
  if (state === "SN") {
    list.push({ date: bussUndBettag(year), name: "Buß- und Bettag" });
  }

  return list.sort((a, b) => a.date.localeCompare(b.date));
}

export function holidaysMap(
  fromDate: string,
  toDate: string,
  state: GermanState,
): Map<string, string> {
  const startYear = Number(fromDate.slice(0, 4));
  const endYear = Number(toDate.slice(0, 4));
  const map = new Map<string, string>();
  for (let year = startYear; year <= endYear; year++) {
    for (const holiday of holidaysForYear(year, state)) {
      if (holiday.date >= fromDate && holiday.date <= toDate) {
        map.set(holiday.date, holiday.name);
      }
    }
  }
  return map;
}

export function holidayOn(day: string, state: GermanState): string | null {
  const year = Number(day.slice(0, 4));
  return (
    holidaysForYear(year, state).find((item) => item.date === day)?.name ?? null
  );
}
