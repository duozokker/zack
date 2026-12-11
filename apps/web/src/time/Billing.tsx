import { useQuery } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import { useId, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input } from "../ui/Input";
import { IconDownload } from "../ui/icons";
import { Menu } from "../ui/Menu";
import { toast } from "../ui/Toast";
import { useTimeSettings, useTimeWrite } from "./actions";
import { EntryLine } from "./Day";
import { Invoice } from "./Invoice";
import { Money } from "./Money";
import {
  dayLabel,
  decimal,
  type Entry,
  freezeReason,
  localDate,
  money,
} from "./model";
import { RangePicker, useDownload, useRange } from "./Report";
import { Quiet, TimeSection } from "./ui";

type Group = { key: string; label: string; customer: string; entries: Entry[] };
export function BillingView({ today }: { today: string }) {
  const language = useLanguage();
  const t = useT();
  const { config, zone } = useTimeSettings();
  const range = useRange(today, "open");
  const [auto, setAuto] = useState(false);
  const [customer, setCustomer] = useState("");
  const filterKey = JSON.stringify([
    range.range.from,
    range.range.to,
    customer,
  ]);
  const [paging, setPaging] = useState<{
    filter: string;
    cursors: (string | undefined)[];
    selection: string[];
  }>(() => ({ filter: filterKey, cursors: [undefined], selection: [] }));
  const [checked, setChecked] = useState<string>();
  const [amounts, setAmounts] = useState(true);
  const [ref, setRef] = useState("");
  const [message, setMessage] = useState("");
  const [confirmation, setConfirmation] = useState<{
    ref: string;
    ids: string[];
    total: number;
    revision: string;
  }>();
  if (paging.filter !== filterKey) {
    setPaging({ filter: filterKey, cursors: [undefined], selection: [] });
    setConfirmation(undefined);
    setChecked(undefined);
    setMessage(confirmation ? t("webTime.dieAuswahlOderDie") : "");
  }
  const { cursors, selection } = paging;
  function page(cursors: (string | undefined)[]) {
    setPaging({ filter: filterKey, cursors, selection: [] });
    setConfirmation(undefined);
    setChecked(undefined);
    setMessage("");
  }
  const { write, busy } = useTimeWrite();
  const download = useDownload();
  const id = useId();
  const clients =
    useQuery(opQuery("client.list", { archived: true })).data ?? [];
  const query = useQuery({
    ...opQuery("time.list", {
      ...range.range,
      actor: "*",
      billable: true,
      invoiced: false,
      client: customer || undefined,
      finishedOnly: true,
      limit: 100,
      before: cursors.at(-1),
    }),
    enabled: range.valid,
  });
  const pending = query.data?.entries ?? [];
  const wanted = new Set(selection);
  const selected = pending.filter((entry) => wanted.has(entry.id));
  const groups = new Map<string, Group>();
  for (const entry of pending) {
    const key = `${entry.client?.id ?? "none"}:${entry.project?.id ?? "none"}`;
    const group: Group = groups.get(key) ?? {
      key,
      label: entry.project?.name ?? t("webTime.ohneProjekt"),
      customer: entry.client?.name ?? t("webTime.ohneKunde"),
      entries: [],
    };
    group.entries.push(entry);
    groups.set(key, group);
  }
  const currency = config?.currency ?? "EUR";
  const active = pending.find((entry) => entry.id === checked);
  // Picking a client from the overview means: bill this. Select it all.
  if (
    auto &&
    query.isSuccess &&
    !query.isFetching &&
    paging.filter === filterKey
  ) {
    setAuto(false);
    setPaging((prior) => ({
      ...prior,
      selection: pending.map(({ id }) => id),
    }));
  }
  const select = (entries: Entry[], checked: boolean) => {
    const ids = new Set(entries.map(({ id }) => id));
    setPaging((prior) => ({
      ...prior,
      selection: checked
        ? [...new Set([...prior.selection, ...ids])]
        : prior.selection.filter((id) => !ids.has(id)),
    }));
  };
  // The server bills the selection as one invoice: lines by project and
  // rate, hours to two decimals. Its figures and revision are what the
  // confirmation shows and what the marking freezes, not a sum of entries.
  const selectedIds = selected.map(({ id }) => id);
  const figures = useQuery({
    ...opQuery("time.invoice_draft", { ids: selectedIds }),
    enabled: selectedIds.length > 0 && selectedIds.length <= 500,
  });
  const billed = figures.data;
  const total = billed?.totals.amountCents;
  // A group's amount is the server's lines for this page's entries of that
  // project, not a sum of entries: the same rounding as the selection total.
  const pageIds = pending.map(({ id }) => id);
  const listed = useQuery({
    ...opQuery("time.invoice_draft", { ids: pageIds }),
    enabled: pageIds.length > 0,
  });
  const projectAmount = new Map<string, number>();
  for (const line of listed.data?.positions ?? []) {
    const slug = line.project?.slug ?? "";
    projectAmount.set(slug, (projectAmount.get(slug) ?? 0) + line.amountCents);
  }
  if (
    confirmation &&
    !busy &&
    (confirmation.revision !== billed?.revision ||
      confirmation.ids.length !== selected.length ||
      selected.some(({ id }) => !confirmation.ids.includes(id)))
  ) {
    setConfirmation(undefined);
    setMessage(t("webTime.dieAuswahlOderDie"));
  }
  const makeAttachment = (format: "pdf" | "xlsx") => {
    void download.prepare({
      kind: "leistungsnachweis",
      format,
      ids: selected.map(({ id }) => id),
      showAmounts: amounts,
      ref: ref.trim() || undefined,
    });
  };
  const requestMark = () => {
    if (!ref.trim()) {
      setMessage(t("webTime.gibDieRechnungsnummerEin"));
      return;
    }
    if (!billed || figures.isFetching) return;
    setMessage("");
    setConfirmation({
      ref: ref.trim(),
      ids: billed.entryIds,
      total: billed.totals.amountCents,
      revision: billed.revision,
    });
  };
  const mark = async () => {
    if (!confirmation) return;
    setMessage("");
    try {
      await write(
        "time.invoice",
        {
          ref: confirmation.ref,
          ids: confirmation.ids,
          revision: confirmation.revision,
        },
        t("webTime.alsAbgerechnetMarkiert"),
      );
      setConfirmation(undefined);
      setPaging((prior) => ({ ...prior, selection: [] }));
      setRef("");
    } catch (error) {
      setMessage(errorText(error));
    }
  };
  return (
    <div className="space-y-6">
      <Money
        today={today}
        picked={customer}
        pick={(id) => {
          setCustomer(id);
          range.setPreset("open");
          setAuto(Boolean(id));
        }}
      >
        {customer && <Invoice client={customer} />}
        {customer && (
          <details className="group rounded-panel border border-line p-3 sm:p-4">
            <summary className="cursor-pointer text-meta font-semibold text-text-2 hover-fine:text-text">
              {t("webTime.einzelneLeistungenAuswaehlen")}
            </summary>
            <div className="mt-4 space-y-4">
              <div className="flex flex-wrap items-end justify-between gap-2">
                <RangePicker model={range} />
              </div>
              {!range.valid && (
                <FieldMessage>
                  {t("webTime.waehleEinEnddatumNach")}
                </FieldMessage>
              )}
              {query.isError && (
                <FieldMessage>{errorText(query.error)}</FieldMessage>
              )}
              <div className="grid grid-cols-1 items-start gap-4 xl:grid-cols-[minmax(0,1.4fr)_minmax(290px,1fr)]">
                <TimeSection
                  title={t("webTime.offeneLeistungen")}
                  action={
                    pending.length > 0 ? (
                      <label className="time-toggle !min-h-8">
                        <input
                          type="checkbox"
                          checked={selected.length === pending.length}
                          onChange={(event) =>
                            select(pending, event.target.checked)
                          }
                        />{" "}
                        {t("webTime.dieseSeiteAuswaehlen")}
                      </label>
                    ) : undefined
                  }
                >
                  {!pending.length && !query.isError && (
                    <Quiet>
                      {query.isPending
                        ? t("webTime.leistungenWerdenGeladen")
                        : t("webTime.keineOffenenLeistungenIm")}
                    </Quiet>
                  )}
                  <div className="space-y-3">
                    {[...groups.values()]
                      .sort(
                        (a, b) =>
                          a.customer.localeCompare(b.customer, "de") ||
                          a.label.localeCompare(b.label, "de"),
                      )
                      .map((group) => {
                        const amount = projectAmount.get(
                          group.entries[0].project?.slug ?? "",
                        );
                        const seconds = group.entries.reduce(
                          (sum, item) => sum + item.roundedSeconds,
                          0,
                        );
                        const rounding =
                          clients.find(
                            (client) =>
                              client.id === group.entries[0].client?.id,
                          )?.roundingMinutes ??
                          config?.roundingMinutes ??
                          0;
                        return (
                          <details
                            key={group.key}
                            className="rounded-card border border-line p-3"
                            open
                          >
                            <summary className="cursor-pointer">
                              <span className="font-semibold">
                                {group.label}
                              </span>
                              <span className="ml-1.5 text-meta text-text-3">
                                {group.customer}
                              </span>
                            </summary>
                            <div className="mt-1 flex flex-wrap items-center justify-between gap-2 text-meta text-text-2">
                              <span className="font-mono">
                                {t("webTime.std", {
                                  decimal: decimal(seconds, language),
                                })}{" "}
                                {amount === undefined
                                  ? "…"
                                  : money(amount, currency, language)}
                              </span>
                              <span>
                                {rounding
                                  ? t("webTime.min", {
                                      rounding,
                                      value:
                                        config?.roundingMode === "nearest"
                                          ? t("webTime.nearestStep")
                                          : t("webTime.roundUp"),
                                    })
                                  : t("webTime.ohneRundung")}
                              </span>
                            </div>
                            <div className="mt-2 border-t border-line">
                              <label className="time-toggle !min-h-9">
                                <input
                                  type="checkbox"
                                  checked={group.entries.every(({ id }) =>
                                    wanted.has(id),
                                  )}
                                  onChange={(event) =>
                                    select(group.entries, event.target.checked)
                                  }
                                />
                                {t("webTime.projektAufDieserSeite")}
                              </label>
                              {group.entries.map((entry) => (
                                <div
                                  key={entry.id}
                                  className="flex items-center gap-2 border-t border-line py-1"
                                >
                                  <label className="time-toggle shrink-0 px-1">
                                    <span className="sr-only">
                                      {t("webTime.eintragAuswaehlen")}
                                    </span>
                                    <input
                                      type="checkbox"
                                      checked={wanted.has(entry.id)}
                                      onChange={(event) =>
                                        select([entry], event.target.checked)
                                      }
                                    />
                                  </label>
                                  <button
                                    type="button"
                                    className="min-w-0 flex-1 truncate text-left text-meta hover-fine:text-strom"
                                    onClick={() => setChecked(entry.id)}
                                  >
                                    {entry.description ||
                                      entry.task?.title ||
                                      entry.person.name}
                                    <span className="block truncate text-[12px] text-text-3">
                                      {dayLabel(
                                        localDate(entry.startedAt, zone),
                                        undefined,
                                        language,
                                      )}{" "}
                                      · {entry.person.name}
                                    </span>
                                  </button>
                                  <span className="shrink-0 text-right font-mono text-meta">
                                    {decimal(entry.roundedSeconds, language)}
                                    <span className="block text-[12px] text-text-3">
                                      {money(
                                        entry.amountCents ?? 0,
                                        currency,
                                        language,
                                      )}
                                    </span>
                                  </span>
                                </div>
                              ))}
                            </div>
                          </details>
                        );
                      })}
                  </div>
                  {(cursors.length > 1 || query.data?.before) && (
                    <div className="mt-3 flex flex-wrap items-center justify-between gap-2 text-meta">
                      <span>
                        {t("webTime.seite", { length: cursors.length })}{" "}
                        {pending.length}{" "}
                        {pending.length === 1
                          ? t("webTime.leistung")
                          : t("webTime.leistungen")}
                      </span>
                      <div className="flex gap-1">
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={cursors.length === 1}
                          onClick={() => page(cursors.slice(0, -1))}
                        >
                          {t("webTime.zurueck")}
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={!query.data?.before}
                          onClick={() => {
                            if (query.data?.before)
                              page([...cursors, query.data.before]);
                          }}
                        >
                          {t("webTime.weitereLeistungen")}
                        </Button>
                      </div>
                    </div>
                  )}
                </TimeSection>
                <TimeSection title={t("webTime.leistungsnachweis")}>
                  <div className="space-y-3">
                    <div className="flex items-center justify-between gap-2 border-b border-line pb-3 text-meta">
                      <span className="text-text-2">
                        {t("webTime.ausgewaehlt", { length: selected.length })}
                      </span>
                      <span className="text-right font-mono font-semibold">
                        {total === undefined
                          ? selected.length
                            ? "…"
                            : money(0, currency, language)
                          : money(total, currency, language)}
                      </span>
                    </div>
                    <label htmlFor={id} className="time-field">
                      {t("webTime.rechnungsnummer")}
                      <Input
                        id={id}
                        value={ref}
                        maxLength={fieldLimits.invoiceRef}
                        placeholder={t("webTime.zBRe2026")}
                        onChange={(event) => {
                          setRef(event.target.value);
                          setMessage("");
                        }}
                      />
                    </label>
                    <label className="time-toggle">
                      <input
                        type="checkbox"
                        checked={amounts}
                        onChange={(event) => setAmounts(event.target.checked)}
                      />{" "}
                      {t("webTime.betraegeImNachweisZeigen")}
                    </label>
                    <Menu
                      label={t("webTime.leistungsnachweisHerunterladen")}
                      trigger={
                        <Button
                          variant="primary"
                          icon={<IconDownload size={16} />}
                          disabled={!selected.length || download.busy}
                        >
                          {t("webTime.leistungsnachweis")}
                        </Button>
                      }
                      items={[
                        { label: "PDF", onSelect: () => makeAttachment("pdf") },
                        {
                          label: t("webTime.excel"),
                          onSelect: () => makeAttachment("xlsx"),
                        },
                      ]}
                    />
                    <div className="border-t border-line pt-3">
                      <Button
                        className="!whitespace-normal"
                        variant="secondary"
                        disabled={
                          !selected.length ||
                          busy ||
                          !billed ||
                          figures.isFetching
                        }
                        onClick={requestMark}
                      >
                        {t("webTime.alsAbgerechnetMarkieren")}
                      </Button>
                    </div>
                    {!confirmation && <FieldMessage>{message}</FieldMessage>}
                  </div>
                </TimeSection>
              </div>
              <Dialog
                open={Boolean(confirmation)}
                onOpenChange={(open) => {
                  if (!open && !busy) {
                    setConfirmation(undefined);
                    setMessage("");
                  }
                }}
                title={t("webTime.alsAbgerechnetMarkieren")}
              >
                {confirmation && (
                  <div className="space-y-3 p-5">
                    <p className="text-body text-text-2">
                      {confirmation.ids.length}{" "}
                      {confirmation.ids.length === 1
                        ? t("webTime.leistung")
                        : t("webTime.leistungen")}{" "}
                      {t("webTime.rechnung", {
                        money: money(confirmation.total, currency, language),
                      })}{" "}
                      {confirmation.ref}
                    </p>
                    <FieldMessage>{message}</FieldMessage>
                    <div className="flex flex-wrap justify-end gap-2">
                      <Button
                        variant="ghost"
                        disabled={busy}
                        onClick={() => {
                          setConfirmation(undefined);
                          setMessage("");
                        }}
                      >
                        {t("webTime.abbrechen")}
                      </Button>
                      <Button
                        variant="primary"
                        disabled={busy}
                        onClick={() => void mark()}
                      >
                        {t("webTime.alsAbgerechnetMarkieren")}
                      </Button>
                    </div>
                  </div>
                )}
              </Dialog>
            </div>
          </details>
        )}
      </Money>
      <PastInvoices amounts={amounts} />
      <Dialog
        open={Boolean(active)}
        onOpenChange={(open) => {
          if (!open) setChecked(undefined);
        }}
        title={t("webTime.leistungPruefen")}
        className="max-h-[80vh] overflow-y-auto"
      >
        {active && (
          <div className="p-5">
            <EntryLine
              entry={active}
              lock={freezeReason(active, config, zone, undefined, language)}
            />
          </div>
        )}
      </Dialog>
    </div>
  );
}

function PastInvoices({ amounts }: { amounts: boolean }) {
  const language = useLanguage();
  const t = useT();
  const { zone, config } = useTimeSettings();
  const query = useQuery(opQuery("time.invoices", {}));
  const { write, busy } = useTimeWrite();
  const download = useDownload();
  const [undo, setUndo] = useState<string>();
  return (
    <TimeSection title={t("webTime.abgerechneteZeiten")}>
      {query.isError && <FieldMessage>{errorText(query.error)}</FieldMessage>}
      {query.isSuccess && !query.data.length && (
        <Quiet>{t("webTime.nochKeineZeitenAbgerechnet")}</Quiet>
      )}
      {query.data?.map(({ ref, invoicedAt, amountCents }) => (
        <div
          key={ref}
          className="flex flex-wrap items-center justify-between gap-2 border-b border-line py-2.5 last:border-0"
        >
          <div className="min-w-0">
            <p className="font-semibold">{ref}</p>
            <p className="text-meta text-text-3">
              {dayLabel(localDate(invoicedAt, zone), undefined, language)} ·{" "}
              {money(amountCents, config?.currency, language)}
            </p>
          </div>
          <Menu
            label={t("webTime.rechnung2", { ref })}
            trigger={
              <Button size="sm" variant="secondary">
                {t("webTime.aktionen")}
              </Button>
            }
            items={[
              {
                label: t("webTime.leistungsnachweisAlsPdf"),
                disabled: download.busy,
                onSelect: () =>
                  void download.prepare({
                    kind: "leistungsnachweis",
                    invoiceRef: ref,
                    format: "pdf",
                    showAmounts: amounts,
                  }),
              },
              {
                label: t("webTime.leistungsnachweisAlsExcel"),
                disabled: download.busy,
                onSelect: () =>
                  void download.prepare({
                    kind: "leistungsnachweis",
                    invoiceRef: ref,
                    format: "xlsx",
                    showAmounts: amounts,
                  }),
              },
              {
                label: t("webTime.abrechnungAufheben"),
                disabled: busy,
                onSelect: () => setUndo(ref),
              },
            ]}
          />
        </div>
      ))}
      <Dialog
        open={Boolean(undo)}
        onOpenChange={(open) => {
          if (!open) setUndo(undefined);
        }}
        title={t("webTime.abrechnungAufheben")}
      >
        <div className="space-y-3 p-5">
          <p className="text-body text-text-2">
            {t("webTime.dieZeitenFuerWerden", { undo: undo ?? "" })}
          </p>
          <Button
            variant="primary"
            disabled={!undo || busy}
            onClick={() => {
              if (undo)
                void write(
                  "time.uninvoice",
                  { ref: undo },
                  t("webTime.invoiceUndone"),
                )
                  .then(() => setUndo(undefined))
                  .catch((error) => toast.error(errorText(error)));
            }}
          >
            {t("webTime.abrechnungAufheben")}
          </Button>
        </div>
      </Dialog>
    </TimeSection>
  );
}
