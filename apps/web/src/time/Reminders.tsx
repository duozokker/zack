import { useQuery } from "@tanstack/react-query";
import type { GermanState } from "@zack/core";
import { type FormEvent, useId, useState } from "react";
import { type PlainKey, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useMe } from "../shell/data";
import { Button } from "../ui/Button";
import { FieldMessage, Input } from "../ui/Input";
import { useTimeSettings, useTimeWrite } from "./actions";
import { ChoiceField } from "./Report";
import { Quiet, TimeSection } from "./ui";

const stateNames: Record<GermanState, PlainKey> = {
  BW: "webTime.stateBw",
  BY: "webTime.stateBy",
  BE: "webTime.stateBe",
  BB: "webTime.stateBb",
  HB: "webTime.stateHb",
  HH: "webTime.stateHh",
  HE: "webTime.stateHe",
  MV: "webTime.stateMv",
  NI: "webTime.stateNi",
  NW: "webTime.stateNw",
  RP: "webTime.stateRp",
  SL: "webTime.stateSl",
  SN: "webTime.stateSn",
  ST: "webTime.stateSt",
  SH: "webTime.stateSh",
  TH: "webTime.stateTh",
} as const;

export function ReminderSettings() {
  const t = useT();
  const me = useMe();
  const { config } = useTimeSettings();
  const prefQuery = useQuery(opQuery("time.preferences", {}));
  const pref = prefQuery.data;
  if (!pref || !config) {
    return (
      <TimeSection title={t("webTime.erinnerungenSchutzUndBundesland")}>
        <Quiet>{t("webTime.persoenlicheZeiteinstellungenWerdenGeladen")}</Quiet>
      </TimeSection>
    );
  }
  return (
    <TimeSection title={t("webTime.erinnerungenSchutzUndBundesland")}>
      <ReminderForm
        key={`${pref.actor}:${pref.targetMinutes ?? ""}:${pref.workStart}:${pref.workEnd}:${pref.reminderEnabled}:${pref.reminderAfterMinutes}:${pref.reminderMaxPerDay}:${pref.cutoffTime ?? ""}:${pref.longRunMinutes}:${pref.holidayState ?? ""}:${config.holidayState}`}
        pref={pref}
        workspaceState={config.holidayState}
        isOwner={me.role === "owner"}
      />
    </TimeSection>
  );
}

function ReminderForm({
  pref,
  workspaceState,
  isOwner,
}: {
  pref: {
    reminderEnabled: boolean;
    workStart: string;
    workEnd: string;
    reminderAfterMinutes: number;
    reminderMaxPerDay: number;
    cutoffTime: string | null;
    longRunMinutes: number;
    holidayState: string | null;
    targetMinutes: number | null;
    effectiveHolidayState: GermanState;
  };
  workspaceState: string;
  isOwner: boolean;
}) {
  const t = useT();
  const stateOptions: [string, string][] = Object.entries(stateNames).map(
    ([code, key]) => [code, `${code} · ${t(key)}`],
  );
  const [enabled, setEnabled] = useState(pref.reminderEnabled);
  const [workStart, setWorkStart] = useState(pref.workStart);
  const [workEnd, setWorkEnd] = useState(pref.workEnd);
  const [afterMin, setAfterMin] = useState(String(pref.reminderAfterMinutes));
  const [maxPerDay, setMaxPerDay] = useState(String(pref.reminderMaxPerDay));
  const [cutoff, setCutoff] = useState(pref.cutoffTime ?? "");
  const [longRunHours, setLongRunHours] = useState(
    String(Math.round((pref.longRunMinutes / 60) * 10) / 10),
  );
  const [personState, setPersonState] = useState(pref.holidayState ?? "");
  // Empty means no target: no "von", no Saldo anywhere.
  const [target, setTarget] = useState(
    pref.targetMinutes === null
      ? ""
      : String(Math.round((pref.targetMinutes / 60) * 100) / 100).replace(
          ".",
          ",",
        ),
  );
  const idTarget = useId();
  const [wsState, setWsState] = useState(workspaceState);
  const [error, setError] = useState("");
  const { write, busy } = useTimeWrite();
  const idStart = useId();
  const idEnd = useId();
  const idAfter = useId();
  const idMax = useId();
  const idCutoff = useId();
  const idLong = useId();

  async function submit(event: FormEvent) {
    event.preventDefault();
    setError("");
    const longMinutes = Math.round(Number(longRunHours.replace(",", ".")) * 60);
    if (
      !Number.isFinite(longMinutes) ||
      longMinutes < 60 ||
      longMinutes > 1440
    ) {
      setError(t("webTime.gibFuerDieMaximale"));
      return;
    }
    const targetMinutes = target.trim()
      ? Math.round(Number(target.replace(",", ".")) * 60)
      : null;
    if (
      targetMinutes !== null &&
      (!Number.isFinite(targetMinutes) ||
        targetMinutes < 0 ||
        targetMinutes > 1440)
    )
      return setError(t("webTime.gibSollstundenZwischen0"));
    try {
      await write(
        "time.preferences_update",
        {
          targetMinutes,
          reminderEnabled: enabled,
          workStart,
          workEnd,
          reminderAfterMinutes: Number(afterMin),
          reminderMaxPerDay: Number(maxPerDay),
          cutoffTime: cutoff.trim() || null,
          longRunMinutes: longMinutes,
          holidayState: personState ? (personState as GermanState) : null,
        },
        t("webTime.persoenlicheZeiteinstellungenGespeichert"),
      );
      if (isOwner && wsState !== workspaceState) {
        await write(
          "time.settings_update",
          { holidayState: wsState as GermanState },
          t("webTime.bundeslandDesArbeitsbereichsGespeichert"),
        );
      }
    } catch (err) {
      setError(errorText(err));
    }
  }

  return (
    <form className="space-y-3" onSubmit={(event) => void submit(event)}>
      <label htmlFor={idTarget} className="time-field">
        {t("webTime.sollstundenProArbeitstag")}
        <Input
          id={idTarget}
          inputMode="decimal"
          placeholder={t("webTime.keine")}
          value={target}
          onChange={(event) => setTarget(event.target.value)}
          className="max-w-[140px]"
        />
        <span className="text-meta text-text-3">
          {t("webTime.leerLassenWennDu")}
        </span>
      </label>
      <label className="time-toggle">
        <input
          type="checkbox"
          checked={enabled}
          onChange={(event) => setEnabled(event.target.checked)}
        />{" "}
        {t("webTime.erinnernWennInMeiner")}
      </label>
      <div className="grid gap-3 sm:grid-cols-2">
        <label htmlFor={idStart} className="time-field">
          {t("webTime.arbeitszeitBeginn")}
          <Input
            id={idStart}
            type="time"
            required
            value={workStart}
            onChange={(event) => setWorkStart(event.target.value)}
          />
        </label>
        <label htmlFor={idEnd} className="time-field">
          {t("webTime.arbeitszeitEnde")}
          <Input
            id={idEnd}
            type="time"
            required
            value={workEnd}
            onChange={(event) => setWorkEnd(event.target.value)}
          />
        </label>
        <label htmlFor={idAfter} className="time-field">
          {t("webTime.erinnernNachMinutenOhne")}
          <Input
            id={idAfter}
            type="number"
            min={5}
            max={480}
            required
            value={afterMin}
            onChange={(event) => setAfterMin(event.target.value)}
          />
        </label>
        <label htmlFor={idMax} className="time-field">
          {t("webTime.maximalProTag")}
          <Input
            id={idMax}
            type="number"
            min={0}
            max={20}
            required
            value={maxPerDay}
            onChange={(event) => setMaxPerDay(event.target.value)}
          />
        </label>
        <label htmlFor={idCutoff} className="time-field">
          {t("webTime.tagesCutOffFuer")}
          <Input
            id={idCutoff}
            type="time"
            value={cutoff}
            onChange={(event) => setCutoff(event.target.value)}
          />
        </label>
        <label htmlFor={idLong} className="time-field">
          {t("webTime.langlaufWarnungNachStunden")}
          <Input
            id={idLong}
            inputMode="decimal"
            required
            value={longRunHours}
            onChange={(event) => setLongRunHours(event.target.value)}
          />
        </label>
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <ChoiceField
          label={t("webTime.meinBundeslandFeiertage")}
          value={personState}
          onChange={setPersonState}
          options={[
            [
              "",
              t("webTime.workspaceHolidayRegion", {
                code: workspaceState,
                name:
                  workspaceState in stateNames
                    ? t(stateNames[workspaceState as GermanState])
                    : workspaceState,
              }),
            ],
            ...stateOptions,
          ]}
        />
        {isOwner && (
          <ChoiceField
            label={t("webTime.bundeslandImArbeitsbereich")}
            value={wsState}
            onChange={setWsState}
            options={stateOptions}
          />
        )}
      </div>
      <p className="text-[12px] text-text-3">
        {t("webTime.keineErinnerungenNachtsAm")}
      </p>
      <FieldMessage>{error}</FieldMessage>
      <Button type="submit" variant="secondary" disabled={busy}>
        {t("webTime.schutzErinnerungenSpeichern")}
      </Button>
    </form>
  );
}
