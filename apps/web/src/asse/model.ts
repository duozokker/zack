import { useQueryClient } from "@tanstack/react-query";
import type { OpInput, OpName, OpOutput } from "@zack/core";
import { formatDate, formatNumber } from "@zack/i18n";
import { useState } from "react";
import { useUndo } from "../history/undo";
import { type Language, useT } from "../i18n";
import { errorText, op, opWithEvents } from "../lib/api";
import { toast } from "../ui/Toast";

export type Asset = OpOutput<"asset.list">[number];
export type AssetKind = Asset["kind"];
export type AssetDetail = OpOutput<"asset.get">;
export type Win = OpOutput<"win.list">[number];
export type Routine = OpOutput<"routine.list">[number];
export type Portfolio = OpOutput<"asset.map">;
export type Node = Portfolio["nodes"][number];

export const category = {
  produkt: "labels.sideProduct",
  kontakt: "webAsse.contact",
  hebel: "webAsse.hebel",
} as const;
export const categoryTab = {
  produkt: "produkte",
  kontakt: "kontakte",
  hebel: "hebel",
} as const;
export const nodeKind = {
  ...category,
  project: "labels.fieldProject",
  idea: "webAsse.idea",
} as const;
export const winKinds = {
  "zahlender-kunde": "webAsse.zahlenderKunde",
  lob: "webAsse.lobZitat",
  launch: "webAsse.launch",
  abschluss: "webAsse.closedWin",
  zahl: "webAsse.numberWin",
  meilenstein: "webAsse.milestone",
} as const;
export const assetState = {
  aktiv: "webAsse.active",
  "läuft von selbst": "webAsse.laeuftVonSelbst",
  geparkt: "webAsse.parked",
  eingestellt: "webAsse.discontinued",
  idee: "webAsse.idea",
  läuft: "webAsse.running",
  automatisiert: "webAsse.automatisiert",
  beendet: "webAsse.ended",
} as const;
export const stateByKind = {
  produkt: ["aktiv", "läuft von selbst", "geparkt", "eingestellt"],
  kontakt: [],
  hebel: ["idee", "läuft", "automatisiert", "beendet"],
} as const;
export const number = (value: number, language: Language) =>
  formatNumber(language, value, { maximumFractionDigits: 2 });
const calendar = {
  day: "numeric",
  month: "short",
  year: "numeric",
  timeZone: "Europe/Berlin",
} as const;
export const formatDay = (at: string, language: Language) =>
  formatDate(language, at, calendar);
export const weekdays = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
export const refFor = (id: string) => `asset:${id}`;
export const shortTitle = (title: string) =>
  title
    .split(/\s+/)
    .slice(0, 2)
    .map((part) => part[0])
    .join("")
    .toUpperCase();

export function formString(data: FormData, key: string) {
  return String(data.get(key) ?? "").trim();
}

export function usePortfolioWrite() {
  const t = useT();
  const client = useQueryClient();
  const offerUndo = useUndo();
  const [busy, setBusy] = useState(false);
  async function write<N extends OpName>(
    name: N,
    input: OpInput<N>,
    undoText?: string,
  ) {
    if (busy) return null;
    setBusy(true);
    try {
      const { data, events } = await opWithEvents(name, input);
      await client.invalidateQueries({ queryKey: ["op"] });
      if (data && typeof data === "object" && "suggestionId" in data)
        toast(t("webAsse.alsVorschlagInDer"));
      if (undoText && events[0]) {
        const [id] = events;
        offerUndo(undoText, async () => {
          await op("history.revert", { id });
          await client.invalidateQueries({ queryKey: ["op"] });
        });
      }
      return data;
    } catch (error) {
      toast.error(errorText(error));
      return null;
    } finally {
      setBusy(false);
    }
  }
  return { write, busy };
}
