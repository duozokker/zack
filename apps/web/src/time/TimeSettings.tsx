import { useQuery } from "@tanstack/react-query";
import type { OpOutput } from "@zack/core";
import { type ComponentProps, useId, useState } from "react";
import {
  type Language,
  type PlainKey,
  type Translate,
  useLanguage,
  useT,
} from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useActors, useMe, useProjects } from "../shell/data";
import type { Actor, Project } from "../tasks/model";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input, Textarea } from "../ui/Input";
import { IconPlus, IconSettings } from "../ui/icons";
import { toast } from "../ui/Toast";
import { useTimeSettings, useTimeWrite } from "./actions";
import { ProjectBudgetBadge } from "./BudgetWarning";
import {
  decimalInput,
  duration,
  localDate,
  money,
  type TimeSettings as Settings,
  weekdayLabel,
} from "./model";
import { ReminderSettings } from "./Reminders";
import { ChoiceField } from "./Report";
import { CapacityBar, Quiet, TimeSection } from "./ui";

type Client = OpOutput<"client.list">[number];
const roundOptions: [string, PlainKey][] = [
  ["0", "webTime.exactRounding"],
  ["6", "webTime.sixMinutes"],
  ["15", "webTime.fifteenMinutes"],
];
const weekDays = [0, 1, 2, 3, 4, 5, 6];
const euro = (value: number | null | undefined, language: Language) =>
  value == null ? "" : decimalInput(value / 100, language);
function asCents(input: string, t: Translate) {
  if (!input.trim()) return null;
  if (!/^\d+(?:[,.]\d{1,2})?$/.test(input.trim()))
    throw new Error(t("webTime.ratesTwoDecimals"));
  return Math.round(Number(input.replace(",", ".")) * 100);
}
function asRounding(value: string): 0 | 6 | 15 {
  return value === "6" ? 6 : value === "15" ? 15 : 0;
}
function TextField({
  label,
  ...props
}: ComponentProps<typeof Input> & { label: string }) {
  const id = useId();
  return (
    <label htmlFor={id} className="time-field">
      {label}
      <Input id={id} {...props} />
    </label>
  );
}
function NoteField({
  label,
  ...props
}: ComponentProps<typeof Textarea> & { label: string }) {
  const id = useId();
  return (
    <label htmlFor={id} className="time-field">
      {label}
      <Textarea id={id} {...props} />
    </label>
  );
}

export function TimeSettingsButton() {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        size="sm"
        square
        variant="ghost"
        className="max-md:!size-11"
        aria-label={t("webTime.zeiteinstellungen")}
        title={t("webTime.zeiteinstellungen")}
        icon={<IconSettings size={19} />}
        onClick={() => setOpen(true)}
      />
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title={t("webTime.zeiteinstellungen")}
        className="max-h-[86vh] overflow-y-auto sm:!w-[min(840px,calc(100vw-32px))]"
      >
        {open && <TimeSettings />}
      </Dialog>
    </>
  );
}

function TimeSettings() {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  const { config } = useTimeSettings();
  const { humans } = useActors();
  const projects = useProjects();
  const owner = me.role === "owner";
  const clients =
    useQuery({ ...opQuery("client.list", { archived: true }), enabled: owner })
      .data ?? [];
  const [client, setClient] = useState<Client | "new">();
  const [person, setPerson] = useState("");
  const [project, setProject] = useState("");
  const staff = humans.find(({ handle }) => handle === person);
  const target = projects.bySlug.get(project);
  if (!config)
    return (
      <div className="p-5">
        <Quiet>{t("webTime.einstellungenWerdenGeladen")}</Quiet>
      </div>
    );
  if (!owner)
    return (
      <div className="space-y-3 p-5 text-body">
        <dl className="grid gap-3 sm:grid-cols-2">
          <div>
            <dt className="text-meta text-text-3">
              {t("webTime.kapazitaetProArbeitstag")}
            </dt>
            <dd className="font-mono">
              {duration(
                (me.dailyCapacityMinutes ?? config.dailyCapacityMinutes) * 60,
              )}{" "}
              {t("webTime.std9")}
            </dd>
          </div>
          <div>
            <dt className="text-meta text-text-3">
              {t("webTime.arbeitstage")}
            </dt>
            <dd>
              {config.workdays
                .map((day) => weekdayLabel(day - 1, language))
                .join(", ")}
            </dd>
          </div>
          <div>
            <dt className="text-meta text-text-3">{t("webTime.zeitzone")}</dt>
            <dd>{config.timezone}</dd>
          </div>
          <div>
            <dt className="text-meta text-text-3">
              {t("webTime.pflichtfelder")}
            </dt>
            <dd>
              {[
                config.requireProject ? t("labels.fieldProject") : "",
                config.requireDescription ? t("errors.fieldTimelineBody") : "",
              ]
                .filter(Boolean)
                .join(", ") || t("webTime.keine")}
            </dd>
          </div>
        </dl>
        <ReminderSettings />
      </div>
    );
  return (
    <div className="space-y-4 p-5">
      <TimeSection title={t("webTime.arbeitsbereich")}>
        <Workspace config={config} />
      </TimeSection>
      <ReminderSettings />
      <TimeSection
        title={t("webTime.kunden")}
        action={
          <Button
            variant="ghost"
            size="sm"
            icon={<IconPlus size={14} />}
            onClick={() => setClient("new")}
          >
            {t("webTime.kundeHinzufuegen")}
          </Button>
        }
      >
        {client ? (
          <ClientForm
            key={client === "new" ? "new" : client.id}
            client={client === "new" ? undefined : client}
            close={() => setClient(undefined)}
          />
        ) : (
          <div className="divide-y divide-line">
            {clients.map((row) => (
              <div
                key={row.id}
                className="flex items-center justify-between gap-2 py-2"
              >
                <div className="min-w-0">
                  <span className="block truncate text-meta font-semibold">
                    {row.name}
                  </span>
                  {row.archivedAt && (
                    <span className="text-[12px] text-text-3">
                      {t("webTime.archiviert")}
                    </span>
                  )}
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => setClient(row)}
                >
                  {t("webTime.bearbeiten")}
                </Button>
              </div>
            ))}
            {!clients.length && <Quiet>{t("webTime.nochKeineKunden")}</Quiet>}
          </div>
        )}
      </TimeSection>
      <TimeSection title={t("webTime.stundensaetzeUndKapazitaet")}>
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="space-y-2">
            <ChoiceField
              label={t("webTime.person")}
              value={person}
              onChange={setPerson}
              options={[
                ["", t("webTime.choosePerson")],
                ...humans.map((row): [string, string] => [
                  row.handle,
                  row.signedIn
                    ? row.name
                    : `${row.name} ${t("webTime.notSignedInSuffix")}`,
                ]),
              ]}
            />
            {staff && (
              <PersonSettings
                key={staff.id}
                person={staff}
                currency={config.currency}
              />
            )}
          </div>
          <div className="space-y-2">
            <ChoiceField
              label={t("labels.fieldProject")}
              value={project}
              onChange={setProject}
              options={[
                ["", t("webTime.projektWaehlen")],
                ...projects.list.map((row): [string, string] => [
                  row.slug,
                  row.name,
                ]),
              ]}
            />
            {target && <ProjectForm key={target.id} project={target} />}
          </div>
        </div>
      </TimeSection>
    </div>
  );
}
function Workspace({ config }: { config: Settings }) {
  const language = useLanguage();
  const t = useT();
  const [rate, setRate] = useState(euro(config.defaultRateCents, language));
  const [capacity, setCapacity] = useState(String(config.dailyCapacityMinutes));
  const [workdays, setWorkdays] = useState(config.workdays);
  const [round, setRound] = useState(String(config.roundingMinutes));
  const [mode, setMode] = useState(config.roundingMode);
  const [locked, setLocked] = useState(config.lockedUntil ?? "");
  const [requireProject, setRequireProject] = useState(config.requireProject);
  const [needDescription, setNeedDescription] = useState(
    config.requireDescription,
  );
  const [company, setCompany] = useState(config.companyName ?? "");
  const [address, setAddress] = useState(config.companyAddress ?? "");
  const [currency, setCurrency] = useState(config.currency);
  const [error, setError] = useState("");
  const { write, busy } = useTimeWrite();
  return (
    <form
      className="space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        void (async () => {
          try {
            setError("");
            await write(
              "time.settings_update",
              {
                currency,
                defaultRateCents: asCents(rate, t),
                dailyCapacityMinutes: Number(capacity),
                workdays,
                roundingMinutes: asRounding(round),
                roundingMode: mode,
                lockedUntil: locked || null,
                requireProject,
                requireDescription: needDescription,
                companyName: company.trim() || null,
                companyAddress: address.trim() || null,
              },
              t("webTime.timeSettingsSaved"),
            );
          } catch (error) {
            setError(errorText(error));
          }
        })();
      }}
    >
      <div className="grid gap-3 sm:grid-cols-2">
        <TextField
          label={t("webTime.standardstundensatz", { currency })}
          value={rate}
          inputMode="decimal"
          onChange={(event) => setRate(event.target.value)}
        />
        <TextField
          label={t("webTime.waehrung")}
          required
          value={currency}
          pattern="[A-Z]{3}"
          maxLength={3}
          onChange={(event) => setCurrency(event.target.value.toUpperCase())}
        />
        <TextField
          label={t("webTime.capacityPerWorkdayMinutes")}
          required
          type="number"
          min={0}
          max={1440}
          value={capacity}
          onChange={(event) => setCapacity(event.target.value)}
        />
        <TextField
          label={t("webTime.zeitenSperrenBis")}
          type="date"
          value={locked}
          onChange={(event) => setLocked(event.target.value)}
        />
        <ChoiceField
          label={t("webTime.rundung")}
          value={round}
          onChange={setRound}
          options={roundOptions.map(([value, key]) => [value, t(key)])}
        />
        <ChoiceField
          label={t("webTime.rundungsart")}
          value={mode}
          onChange={(value) => setMode(value === "nearest" ? "nearest" : "up")}
          options={[
            ["up", t("webTime.roundUp")],
            ["nearest", t("webTime.roundNearest")],
          ]}
        />
      </div>
      <fieldset>
        <legend className="text-meta text-text-2">
          {t("webTime.arbeitstage")}
        </legend>
        <div className="flex flex-wrap gap-x-3">
          {weekDays.map((index) => (
            <label key={index} className="time-toggle">
              <input
                type="checkbox"
                checked={workdays.includes(index + 1)}
                onChange={(event) =>
                  setWorkdays(
                    event.target.checked
                      ? [...workdays, index + 1]
                      : workdays.filter((value) => value !== index + 1),
                  )
                }
              />{" "}
              {weekdayLabel(index, language)}
            </label>
          ))}
        </div>
      </fieldset>
      <div className="flex flex-wrap gap-x-3">
        <label className="time-toggle">
          <input
            type="checkbox"
            checked={requireProject}
            onChange={(event) => setRequireProject(event.target.checked)}
          />{" "}
          {t("webTime.projektErforderlich")}
        </label>
        <label className="time-toggle">
          <input
            type="checkbox"
            checked={needDescription}
            onChange={(event) => setNeedDescription(event.target.checked)}
          />{" "}
          {t("webTime.beschreibungErforderlich")}
        </label>
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <TextField
          label={t("webTime.firmaAufDemLeistungsnachweis")}
          value={company}
          onChange={(event) => setCompany(event.target.value)}
        />
        <NoteField
          label={t("webTime.firmenadresse")}
          value={address}
          onChange={(event) => setAddress(event.target.value)}
        />
      </div>
      <FieldMessage>{error}</FieldMessage>
      <Button variant="primary" type="submit" disabled={busy}>
        {t("webTime.einstellungenSpeichern")}
      </Button>
    </form>
  );
}

function ClientForm({ client, close }: { client?: Client; close: () => void }) {
  const t = useT();
  const [name, setName] = useState(client?.name ?? "");
  const [address, setAddress] = useState(client?.address ?? "");
  const [rounding, setRounding] = useState(
    client?.roundingMinutes == null ? "" : String(client.roundingMinutes),
  );
  const [error, setError] = useState("");
  const { write, busy } = useTimeWrite();
  return (
    <form
      className="space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        const input = {
          name,
          address: address || null,
          roundingMinutes: rounding ? asRounding(rounding) : null,
        };
        void (
          client
            ? write(
                "client.update",
                { ...input, client: client.id },
                t("webTime.clientUpdated"),
              )
            : write("client.create", input, t("webTime.clientCreated"))
        )
          .then(close)
          .catch((error) => setError(errorText(error)));
      }}
    >
      <div className="grid gap-3 sm:grid-cols-2">
        <TextField
          label={t("settings.name")}
          value={name}
          required
          onChange={(event) => setName(event.target.value)}
        />
        <ChoiceField
          label={t("webTime.rundung")}
          value={rounding}
          onChange={setRounding}
          options={[["", t("webTime.useWorkspace")], ...roundOptions]}
        />
      </div>
      <NoteField
        label={t("webTime.rechnungsadresse")}
        value={address}
        onChange={(event) => setAddress(event.target.value)}
      />
      <FieldMessage>{error}</FieldMessage>
      <div className="flex flex-wrap gap-2">
        <Button type="submit" variant="primary" disabled={busy}>
          {t("webTime.kundeSpeichern")}
        </Button>
        <Button variant="ghost" onClick={close}>
          {t("webTime.abbrechen")}
        </Button>
        {client && (
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => {
              void write(
                "client.archive",
                { client: client.id, archived: !client.archivedAt },
                client.archivedAt
                  ? t("webTime.clientRestored")
                  : t("webTime.clientArchived"),
              )
                .then(close)
                .catch((error) => setError(errorText(error)));
            }}
          >
            {client.archivedAt
              ? t("webTime.wiederherstellen")
              : t("webTime.archivieren")}
          </Button>
        )}
      </div>
    </form>
  );
}

function PersonSettings({
  person,
  currency,
}: {
  person: Actor;
  currency: string;
}) {
  const language = useLanguage();
  const t = useT();
  const [rate, setRate] = useState(euro(person.hourlyRateCents, language));
  const [cost, setCost] = useState(euro(person.costRateCents, language));
  const [capacity, setCapacity] = useState(
    person.dailyCapacityMinutes?.toString() ?? "",
  );
  const { write, busy } = useTimeWrite();
  return (
    <form
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault();
        void (async () => {
          try {
            await write(
              "actor.update",
              {
                handle: person.handle,
                hourlyRateCents: asCents(rate, t),
                costRateCents: asCents(cost, t),
                dailyCapacityMinutes: capacity ? Number(capacity) : null,
              },
              t("webTime.personUpdated"),
            );
          } catch (error) {
            toast.error(errorText(error));
          }
        })();
      }}
    >
      <TextField
        label={t("webTime.stundensatz", { currency })}
        value={rate}
        inputMode="decimal"
        onChange={(event) => setRate(event.target.value)}
      />
      <TextField
        label={t("webTime.interneKostenProStunde", { currency })}
        value={cost}
        inputMode="decimal"
        onChange={(event) => setCost(event.target.value)}
      />
      <TextField
        label={t("webTime.kapazitaetInMinuten")}
        placeholder={t("webTime.arbeitsbereich")}
        type="number"
        min={0}
        max={1440}
        value={capacity}
        onChange={(event) => setCapacity(event.target.value)}
      />
      <Button type="submit" variant="secondary" disabled={busy}>
        {t("webTime.personSpeichern")}
      </Button>
    </form>
  );
}

export function ProjectForm({
  project,
  onDone,
}: {
  project: Project;
  onDone?: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  const { config } = useTimeSettings();
  const owner = me.role === "owner";
  const clients =
    useQuery(opQuery("client.list", { archived: true })).data ?? [];
  const [client, setClient] = useState(project.clientId ?? "");
  const [billable, setBillable] = useState(project.billable);
  const [rate, setRate] = useState(euro(project.hourlyRateCents, language));
  const [budget, setBudget] = useState(
    project.budgetMinutes == null
      ? ""
      : decimalInput(project.budgetMinutes / 60, language),
  );
  const [error, setError] = useState("");
  const { write, busy } = useTimeWrite();
  return (
    <form
      className="space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        void (async () => {
          try {
            setError("");
            const hours = budget.trim().replace(",", ".");
            if (hours && !/^\d+(?:\.\d+)?$/.test(hours))
              throw new Error(t("webTime.budgetInHours"));
            await write(
              "project.update",
              {
                slug: project.slug,
                client: client || null,
                billable,
                hourlyRateCents: owner ? asCents(rate, t) : undefined,
                budgetMinutes: hours ? Math.round(Number(hours) * 60) : null,
              },
              t("webTime.projectTimeUpdated"),
            );
            onDone?.();
          } catch (error) {
            setError(errorText(error));
          }
        })();
      }}
    >
      <ChoiceField
        label={t("webTime.kunde")}
        value={client}
        onChange={setClient}
        options={[
          ["", t("webTime.noClient")],
          ...clients.map((row): [string, string] => [row.id, row.name]),
        ]}
      />
      {owner && (
        <TextField
          label={t("webTime.stundensatz2", {
            value: config?.currency ?? "EUR",
          })}
          value={rate}
          inputMode="decimal"
          onChange={(event) => setRate(event.target.value)}
        />
      )}
      <TextField
        label={t("webTime.zeitbudgetInStunden")}
        value={budget}
        inputMode="decimal"
        onChange={(event) => setBudget(event.target.value)}
      />
      <label className="time-toggle">
        <input
          type="checkbox"
          checked={billable}
          onChange={(event) => setBillable(event.target.checked)}
        />{" "}
        {t("webTime.neueEintraegeSindAbrechenbar")}
      </label>
      <FieldMessage>{error}</FieldMessage>
      <Button type="submit" variant="secondary" disabled={busy}>
        {t("webTime.projektSpeichern")}
      </Button>
    </form>
  );
}

export function ProjectTime({ project }: { project: Project }) {
  const language = useLanguage();
  const t = useT();
  const { zone } = useTimeSettings();
  const [open, setOpen] = useState(false);
  const time = useQuery(
    opQuery("time.report", {
      from: "2000-01-01",
      to: localDate(new Date(), zone),
      projects: [project.slug],
      groupBy: ["project"],
      finishedOnly: true,
    }),
  ).data;
  return (
    <div className="mt-3">
      <TimeSection
        title={t("webTime.projektzeit")}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon={<IconSettings size={14} />}
            onClick={() => setOpen(true)}
          >
            {t("webTime.zeiteinstellungen")}
          </Button>
        }
      >
        <div className="flex flex-wrap justify-between gap-2 text-meta">
          <span className="font-mono text-text">
            {t("webTime.std8", { duration: duration(time?.totals.seconds) })}
            {project.budgetMinutes != null
              ? t("webTime.std10", {
                  duration: duration(project.budgetMinutes * 60),
                })
              : ""}
          </span>
          {time?.totals.amountCents !== undefined && (
            <span className="font-mono text-text">
              {money(time.totals.amountCents, time.totals.currency, language)}
            </span>
          )}
        </div>
        {project.budgetMinutes != null && (
          <div className="mt-2">
            <CapacityBar
              seconds={time?.totals.seconds ?? 0}
              capacity={project.budgetMinutes * 60}
            />
          </div>
        )}
        {project.client && (
          <p className="mt-2 text-meta text-text-3">{project.client.name}</p>
        )}
        <ProjectBudgetBadge project={project} />
      </TimeSection>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title={t("webTime.zeiteinstellungenDesProjekts")}
      >
        {open && (
          <div className="p-5">
            <ProjectForm project={project} onDone={() => setOpen(false)} />
          </div>
        )}
      </Dialog>
    </div>
  );
}
