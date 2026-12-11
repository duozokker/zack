import { useQuery } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import { useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { EmptyState } from "../ui/EmptyState";
import { Input } from "../ui/Input";
import { IconPin, IconPlus } from "../ui/icons";
import {
  formatDay,
  formString,
  nodeKind,
  type Portfolio,
  usePortfolioWrite,
  type Win,
  winKinds,
} from "./model";
import { AgentMark, Field, Select } from "./Parts";

export function WinCard({
  win,
  hero = false,
  belongs,
  children,
}: {
  win: Win;
  hero?: boolean;
  belongs?: string;
  children?: React.ReactNode;
}) {
  const language = useLanguage();
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const quote = win.kind === "lob";
  return (
    <article
      data-long={win.sentence.length > 165 || undefined}
      className={
        hero ? "asse-win asse-win-hero glass-tile" : "asse-win glass-tile"
      }
    >
      <div className="asse-win-kicker">
        <span>
          {win.pinned && <IconPin size={14} />}
          {t(winKinds[win.kind])}
        </span>
        {children}
      </div>
      {quote ? (
        <>
          <blockquote className={expanded ? undefined : "max-sm:line-clamp-3"}>
            {t("webAsse.winQuote", {
              quote: win.sentence.replace(/^[„“"»]|[“”"«]$/g, ""),
            })}
          </blockquote>
          <button
            className="press min-h-11 text-meta sm:hidden"
            type="button"
            aria-expanded={expanded}
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? t("webAsse.wenigerAnzeigen") : t("webAsse.ganzesZitat")}
          </button>
        </>
      ) : (
        <p className="asse-fact">{win.sentence}</p>
      )}
      <div className="asse-byline">
        {win.contact && <strong>{win.contact}</strong>}
        {belongs && <span>{belongs}</span>}
        <time dateTime={win.at}>{formatDay(win.at, language)}</time>
        {win.agentWritten && <AgentMark />}
      </div>
      {win.evidence && !hero && (
        <details className="asse-evidence">
          <summary>{t("webAsse.belegAusDemTranskript")}</summary>
          <p>{win.evidence}</p>
        </details>
      )}
    </article>
  );
}

export function WinCapture({
  open,
  close,
  win,
  of,
}: {
  open: boolean;
  close: () => void;
  win?: Win;
  of?: string;
}) {
  const t = useT();
  return (
    <Dialog
      open={open}
      onOpenChange={(value) => !value && close()}
      title={
        win ? t("webAsse.erfolgBearbeiten") : t("webAsse.erfolgFesthalten")
      }
      className="asse-dialog"
      placement="top"
    >
      {open && <WinForm win={win} of={of} close={close} />}
    </Dialog>
  );
}

function WinForm({
  win,
  of,
  close,
}: {
  win?: Win;
  of?: string;
  close: () => void;
}) {
  const t = useT();
  const { data: map } = useQuery(opQuery("asset.map", {}));
  const { write, busy } = usePortfolioWrite();
  const [belongs, setBelongs] = useState(win?.of ?? of ?? "");
  const [contact, setContact] = useState(win?.contactId ?? "");
  const sentenceInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    sentenceInput.current?.focus();
  }, []);
  return (
    <form
      className="asse-form px-6 pt-4 pb-6"
      onSubmit={async (event) => {
        event.preventDefault();
        const data = new FormData(event.currentTarget);
        const sentence = formString(data, "sentence");
        if (!sentence) return;
        const values = {
          sentence,
          kind: (formString(data, "kind") || "meilenstein") as Win["kind"],
          of: belongs || null,
          contactId: contact || null,
          at: formString(data, "at") || undefined,
        };
        const result = win
          ? await write("win.update", { id: win.id, ...values })
          : await write("win.add", values, t("webAsse.winRecorded"));
        if (result) close();
      }}
    >
      <Field label={t("webAsse.wasHatGeklappt")}>
        <Input
          ref={sentenceInput}
          name="sentence"
          required
          maxLength={fieldLimits.winSentence}
          placeholder={t("webAsse.einSatzDerBleibt")}
          defaultValue={win?.sentence}
        />
      </Field>
      <details open={win ? true : undefined} className="asse-form-details">
        <summary>{t("webAsse.artZuordnungUndDatum")}</summary>
        <div className="asse-form-grid">
          <Field label={t("webAsse.art")}>
            <Select name="kind" defaultValue={win?.kind ?? "meilenstein"}>
              {Object.entries(winKinds).map(([key, label]) => (
                <option key={key} value={key}>
                  {t(label)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t("webAsse.datum")}>
            <Input type="date" name="at" defaultValue={win?.at} />
          </Field>
          <Field label={t("webAsse.gehoertZu")}>
            <Select
              value={belongs}
              onChange={(event) => setBelongs(event.target.value)}
            >
              {belongs && !map?.nodes.some(({ id }) => id === belongs) && (
                <option value={belongs}>
                  {t("webAsse.bisherigeZuordnung")}
                </option>
              )}
              <option value="">{t("webAsse.ohneZuordnung")}</option>
              {map?.nodes.map((node) => (
                <option key={node.id} value={node.id}>
                  {node.title} · {t(nodeKind[node.kind])}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t("webAsse.vonWem")}>
            <Select
              value={contact}
              onChange={(event) => setContact(event.target.value)}
            >
              {contact &&
                !map?.nodes.some(({ id }) => id === `asset:${contact}`) && (
                  <option value={contact}>
                    {win?.contact ?? t("webAsse.bisherigerKontakt")}
                  </option>
                )}
              <option value="">{t("webAsse.ohneKontakt")}</option>
              {map?.nodes
                .filter((node) => node.kind === "kontakt")
                .map((node) => (
                  <option key={node.id} value={node.id.slice(6)}>
                    {node.title}
                  </option>
                ))}
            </Select>
          </Field>
        </div>
      </details>
      <div className="asse-form-actions">
        {win && (
          <Button
            variant="ghost"
            className="mr-auto text-glut"
            disabled={busy}
            onClick={async () => {
              if (
                await write(
                  "win.remove",
                  { id: win.id },
                  t("webAsse.winRemoved"),
                )
              )
                close();
            }}
          >
            {t("webAsse.entfernen")}
          </Button>
        )}
        <Button variant="ghost" onClick={close}>
          {t("webAsse.abbrechen")}
        </Button>
        <Button variant="primary" type="submit" disabled={busy}>
          {t("settings.save")}
        </Button>
      </div>
    </form>
  );
}

export function WinWall({
  focus,
  map,
  capture,
}: {
  focus?: string;
  map?: Portfolio;
  capture: () => void;
}) {
  const t = useT();
  const [kind, setKind] = useState<Win["kind"] | "">("");
  const [of, setOf] = useState("");
  const [edit, setEdit] = useState<Win>();
  const { data: wins, isError } = useQuery(
    opQuery("win.list", { kind: kind || undefined, of: of || undefined }),
  );
  const { write, busy } = usePortfolioWrite();
  const focused = useRef<HTMLElement>(null);
  const loaded = !!wins;
  useEffect(() => {
    if (loaded && focus) focused.current?.scrollIntoView({ block: "center" });
  }, [loaded, focus]);
  return (
    <section aria-label={t("webAsse.erfolge")}>
      <div className="asse-filters">
        <Select
          aria-label={t("webAsse.artDesErfolgs")}
          value={kind}
          onChange={(event) => setKind(event.target.value as Win["kind"] | "")}
        >
          <option value="">{t("webAsse.alleArten")}</option>
          {Object.entries(winKinds).map(([key, label]) => (
            <option key={key} value={key}>
              {t(label)}
            </option>
          ))}
        </Select>
        <Select
          aria-label={t("webAsse.erfolgeNachAssFiltern")}
          value={of}
          onChange={(event) => setOf(event.target.value)}
        >
          <option value="">{t("webAsse.alleAsse")}</option>
          {map?.nodes
            .filter(({ kind }) => kind !== "project" && kind !== "idea")
            .map((node) => (
              <option key={node.id} value={node.id}>
                {node.title}
              </option>
            ))}
        </Select>
      </div>
      {isError && (
        <p role="alert" className="asse-notice">
          {t("webAsse.dieErfolgeKonntenNicht")}
        </p>
      )}
      {!wins && !isError && (
        <p className="asse-notice">{t("webAsse.erfolgeWerdenGeladen")}</p>
      )}
      {wins?.length === 0 && (
        <EmptyState
          className="glass-tile rounded-[26px]"
          action={
            kind || of ? (
              <Button
                onClick={() => {
                  setKind("");
                  setOf("");
                }}
              >
                {t("webAsse.filterZuruecksetzen")}
              </Button>
            ) : (
              <Button onClick={capture} icon={<IconPlus />}>
                {t("webAsse.erfolgFesthalten")}
              </Button>
            )
          }
        >
          {kind || of
            ? t("webAsse.zuDiesenFilternGibt2")
            : t("webAsse.hierIstPlatzFuer")}
        </EmptyState>
      )}
      <div className="asse-wall">
        {wins?.map((win) => (
          <div
            key={win.id}
            ref={
              focus === win.id
                ? (node) => {
                    focused.current = node;
                  }
                : undefined
            }
            className="asse-wall-item"
            data-focused={focus === win.id || undefined}
          >
            <WinCard
              win={win}
              belongs={map?.nodes.find(({ id }) => id === win.of)?.title}
            >
              <div className="asse-win-actions">
                <Button
                  square
                  size="sm"
                  variant="ghost"
                  icon={<IconPin size={15} />}
                  aria-label={
                    win.pinned
                      ? t("webAsse.anheftungLoesen")
                      : t("webAsse.erfolgAnheften")
                  }
                  aria-pressed={win.pinned}
                  disabled={busy}
                  onClick={() =>
                    void write("win.update", {
                      id: win.id,
                      pinned: !win.pinned,
                    })
                  }
                />
                <Button size="sm" variant="ghost" onClick={() => setEdit(win)}>
                  {t("webAsse.bearbeiten")}
                </Button>
              </div>
            </WinCard>
          </div>
        ))}
      </div>
      {edit && <WinCapture open win={edit} close={() => setEdit(undefined)} />}
    </section>
  );
}
