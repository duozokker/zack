import { useQuery } from "@tanstack/react-query";
import { type FormEvent, useId, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useActors, useProjects } from "../shell/data";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { FieldMessage, Input } from "../ui/Input";
import { Menu } from "../ui/Menu";
import { toast } from "../ui/Toast";
import { useTimeWrite } from "./actions";
import { dayLabel, decimal, decimalInput, money } from "./model";
import { useDownload } from "./Report";

/**
 * One client's invoice, ready: the positions as the invoice will show them,
 * what is missing (asked right here, once), and three ways out — hand it to
 * an owner's agent, take the Leistungsnachweis, or enter the invoice number.
 * All three use the one set of entries the draft shows. Keyed by client, so a
 * number typed for one client never lands on another.
 */

export function Invoice({ client }: { client: string }) {
  const language = useLanguage();
  const t = useT();
  const draft = useQuery(opQuery("time.invoice_draft", { client })).data;
  const projects = useProjects();
  const actors = useActors();
  const download = useDownload();
  const { write, busy } = useTimeWrite();
  const [ref, setRef] = useState("");
  const [message, setMessage] = useState("");
  const refId = useId();
  if (!draft?.client) return <p className="px-1 text-meta text-text-2">…</p>;
  const customer = draft.client;
  if (!draft.entryIds.length)
    return (
      <p className="px-1 text-meta text-text-2">
        {t("webTime.fuerIstAllesAbgerechnet", { name: customer.name })}
      </p>
    );
  // The figures are for owners: only an owner's agent writes the invoice.
  const agents = actors.agents.filter(
    (agent) =>
      !agent.disabledAt &&
      agent.ownerId &&
      actors.byId.get(agent.ownerId)?.role === "owner",
  );
  const missingRates = draft.missing
    .filter((item) => item.startsWith("rate:"))
    .map((item) => item.slice(5));
  const held = draft.claim;
  function handOff(agent: string) {
    if (!draft) return;
    setMessage("");
    // The revision names the time shown here; time added since is refused.
    void write(
      "time.invoice_handoff",
      { client: customer.id, agent, revision: draft.revision },
      t("webTime.rechnungAnGegeben", {
        value: actors.byHandle.get(agent)?.name ?? agent,
      }),
    ).catch((error) => setMessage(errorText(error)));
  }
  async function mark(event: FormEvent) {
    event.preventDefault();
    if (!draft || !ref.trim())
      return setMessage(t("webTime.gibDieRechnungsnummerEin"));
    setMessage("");
    try {
      await write(
        "time.invoice",
        { ...draft.afterwards.input, ref: ref.trim() },
        `${customer.name} · Rechnung ${ref.trim()} eingetragen`,
      );
      setRef("");
    } catch (error) {
      setMessage(errorText(error));
    }
  }
  const handButton = (
    <Button
      variant="primary"
      disabled={busy || !agents.length || draft.missing.length > 0}
      title={
        !agents.length
          ? t("webTime.verbindeZuerstEinenAgenten")
          : draft.missing.length
            ? t("webTime.erstAdresseUndStundensatz")
            : undefined
      }
      onClick={() => agents.length === 1 && handOff(agents[0].handle)}
    >
      {t("webTime.rechnungAnAgentGeben")}
    </Button>
  );
  return (
    <section
      aria-label={t("webTime.rechnungFuer", { name: customer.name })}
      className="glass-tile space-y-4 rounded-panel border border-line p-4 sm:p-5"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 className="text-title font-semibold">
          {t("webTime.rechnungFuer2")} {customer.name}
        </h2>
        <p className="text-meta text-text-2">
          {dayLabel(draft.from, undefined, language)} –{" "}
          {dayLabel(draft.to, undefined, language)}
        </p>
      </div>
      <div className="space-y-1">
        {draft.positions.map((item) => (
          <div
            key={`${item.project?.slug}-${item.rateCents}`}
            className="flex flex-wrap items-baseline gap-x-3 text-body"
          >
            <span className="flex min-w-0 basis-full items-center gap-2 sm:flex-1 sm:basis-auto">
              <Bead
                hue={item.project ? projects.hue(item.project.slug) : undefined}
              />
              <span className="truncate">
                {item.project?.name ?? t("webTime.ohneProjekt")}
              </span>
            </span>
            <span className="font-mono text-meta tabular-nums text-text-2 max-sm:pl-4">
              {t("webTime.std2", {
                hours: decimal(item.hours * 3600, language),
              })}{" "}
              {item.rateCents === null ? (
                <span className="text-bernstein">{t("webTime.satzFehlt")}</span>
              ) : (
                money(item.rateCents, draft.currency, language)
              )}
            </span>
            <span className="ml-auto w-28 shrink-0 text-right font-mono tabular-nums">
              {money(item.amountCents, draft.currency, language)}
            </span>
          </div>
        ))}
        <div className="flex items-baseline gap-3 border-t border-line pt-2 text-body font-semibold">
          <span className="flex-1 whitespace-nowrap">
            {t("webTime.summeNetto")}
          </span>
          <span className="font-mono text-meta tabular-nums text-text-2">
            {t("webTime.std3", {
              hours: decimal(draft.totals.hours * 3600, language),
            })}
          </span>
          <span className="w-28 shrink-0 text-right font-mono tabular-nums">
            {money(draft.totals.amountCents, draft.currency, language)}
          </span>
        </div>
      </div>
      {held && (
        <p className="text-meta text-text-2">
          {held.task
            ? t("webTime.beiZInArbeit", { num: held.task.num })
            : t("webTime.fuerEineRechnungReserviert")}
        </p>
      )}
      {draft.remaining > 0 && (
        <p className="text-meta text-text-2">
          {t("webTime.nochWeitereEintraegeKommen", {
            remaining: draft.remaining,
          })}
        </p>
      )}
      {draft.missing.includes("address") && (
        <Address client={customer.id} name={customer.name} />
      )}
      {missingRates.map((slug) => (
        <Rate
          key={slug}
          slug={slug}
          from={draft.from}
          to={draft.to}
          name={projects.bySlug.get(slug)?.name ?? slug}
        />
      ))}
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button
          variant="ghost"
          onClick={() =>
            void download.prepare({
              ...draft.export.input,
              showAmounts: true,
            })
          }
        >
          {t("webTime.leistungsnachweis")}
        </Button>
        {held ? (
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() =>
              void write(
                "time.uninvoice",
                { claim: held.task ? `Z-${held.task.num}` : held.id },
                t("webTime.entriesRetrieved"),
              ).catch((error) => setMessage(errorText(error)))
            }
          >
            {t("webTime.zurueckholen")}
          </Button>
        ) : agents.length > 1 && !draft.missing.length ? (
          <Menu
            label={t("webTime.rechnungAnAgentGeben")}
            trigger={handButton}
            items={agents.map((agent) => ({
              label: agent.name,
              onSelect: () => handOff(agent.handle),
            }))}
          />
        ) : (
          handButton
        )}
      </div>
      <form
        onSubmit={(event) => void mark(event)}
        className="flex flex-wrap items-center gap-2 border-t border-line pt-3"
      >
        <label htmlFor={refId} className="text-meta text-text-2">
          {t("webTime.rechnungGeschrieben")}
        </label>
        <Input
          id={refId}
          value={ref}
          placeholder={t("webTime.rechnungsnummer")}
          onChange={(event) => setRef(event.target.value)}
          className="max-w-[200px]"
        />
        <Button
          type="submit"
          variant="secondary"
          disabled={busy || missingRates.length > 0}
        >
          {t("webTime.alsAbgerechnetMarkieren")}
        </Button>
      </form>
      <FieldMessage>{message}</FieldMessage>
    </section>
  );
}

function Address({ client, name }: { client: string; name: string }) {
  const t = useT();
  const { write, busy } = useTimeWrite();
  const [text, setText] = useState("");
  const id = useId();
  return (
    <form
      className="space-y-2 rounded-card border border-dashed border-bernstein/60 p-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (!text.trim()) return;
        void write(
          "client.update",
          { client, address: text.trim() },
          t("webTime.billingAddressSaved"),
        ).catch((error) => toast.error(errorText(error)));
      }}
    >
      <label htmlFor={id} className="block text-meta text-bernstein">
        {t("webTime.rechnungsadresseFuerFehlt", { name })}
      </label>
      <textarea
        id={id}
        rows={3}
        value={text}
        placeholder={t("webTime.strasseUndNummerPlz")}
        onChange={(event) => setText(event.target.value)}
        className="well w-full rounded-control px-3 py-2 text-body"
      />
      <div className="flex justify-end">
        <Button type="submit" size="sm" variant="secondary" disabled={busy}>
          {t("settings.save")}
        </Button>
      </div>
    </form>
  );
}

function Rate({
  slug,
  name,
  from,
  to,
}: {
  slug: string;
  name: string;
  from: string;
  to: string;
}) {
  const language = useLanguage();
  const t = useT();
  const { write, busy } = useTimeWrite();
  const [text, setText] = useState("");
  const id = useId();
  return (
    <form
      className="flex flex-wrap items-center gap-2 rounded-card border border-dashed border-bernstein/60 p-3"
      onSubmit={(event) => {
        event.preventDefault();
        const cents = Math.round(Number(text.replace(",", ".")) * 100);
        if (!Number.isFinite(cents) || cents <= 0) return;
        // The rate goes on the project; open entries take it at once.
        void write(
          "project.update",
          { slug, hourlyRateCents: cents },
          t("webTime.rateSaved"),
        )
          .then(() =>
            write(
              "time.rerate",
              { from, to, project: slug },
              t("webTime.openEntriesRepriced"),
            ),
          )
          .catch((error) => toast.error(errorText(error)));
      }}
    >
      <label htmlFor={id} className="flex-1 text-meta text-bernstein">
        {t("webTime.stundensatzFuerFehlt", { name })}
      </label>
      <Input
        id={id}
        inputMode="decimal"
        value={text}
        placeholder={decimalInput(95, language)}
        onChange={(event) => setText(event.target.value)}
        className="max-w-[120px]"
      />
      <Button type="submit" size="sm" variant="secondary" disabled={busy}>
        {t("settings.save")}
      </Button>
    </form>
  );
}
