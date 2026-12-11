import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { useDeferredValue, useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";
import { Input } from "../ui/Input";
import { IconChevron, IconClock, IconPlus, IconSearch } from "../ui/icons";
import {
  type Asset,
  type AssetKind,
  assetState,
  category,
  formatDay,
  formString,
  shortTitle,
  stateByKind,
  usePortfolioWrite,
} from "./model";
import { AgentMark, AssetLabel, Heading, Rating, Select } from "./Parts";

const copy = {
  produkt: {
    heading: "labels.tierProducts",
    create: "webAsse.produktAnlegen",
    empty: "webAsse.hierSammelstDuProdukte",
  },
  kontakt: {
    heading: "webAsse.kontakte",
    create: "webAsse.kontaktAnlegen",
    empty: "webAsse.halteFestWenDu",
  },
  hebel: {
    heading: "webAsse.hebel",
    create: "webAsse.hebelAnlegen",
    empty: "webAsse.sammleWegeZuMehr",
  },
} as const;

export function AssetsList({
  kind,
  open,
}: {
  kind: AssetKind;
  open: (id: string) => void;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState<Asset["status"]>(null);
  const [adding, setAdding] = useState(false);
  const [matrix, setMatrix] = useState(false);
  const deferred = useDeferredValue(query.trim());
  const { data: assets, isError } = useQuery({
    ...opQuery("asset.list", {
      kind,
      status: status ?? undefined,
      query: deferred || undefined,
    }),
    placeholderData: keepPreviousData,
  });
  const labels = copy[kind];
  return (
    <section aria-label={t(labels.heading)}>
      <Heading
        action={
          !adding && (
            <Button
              variant="primary"
              icon={<IconPlus />}
              className="min-h-10"
              onClick={() => setAdding(true)}
            >
              {t(labels.create)}
            </Button>
          )
        }
      >
        {t(labels.heading)}
      </Heading>
      {adding && (
        <InlineAsset kind={kind} close={() => setAdding(false)} open={open} />
      )}
      <div className="asse-list-tools">
        <div className="asse-filters">
          <div className="asse-search">
            <IconSearch size={16} />
            <Input
              type="search"
              aria-label={t("webAsse.searchAssetKind", {
                kind: t(labels.heading),
              })}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("webAsse.suchen")}
              maxLength={fieldLimits.assetQuery}
            />
          </div>
          {kind !== "kontakt" && (
            <Select
              aria-label={t("webAsse.status")}
              value={status ?? ""}
              onChange={(event) =>
                setStatus((event.target.value || null) as Asset["status"])
              }
            >
              <option value="">{t("webAsse.alleZustaende")}</option>
              {stateByKind[kind].map((state) => (
                <option key={state} value={state}>
                  {t(assetState[state])}
                </option>
              ))}
            </Select>
          )}
        </div>
        {kind === "hebel" && (
          <div className="asse-lever-tools">
            <fieldset className="segmented">
              <legend className="sr-only">{t("webAsse.ansicht")}</legend>
              <button
                type="button"
                className="segment"
                aria-pressed={!matrix}
                onClick={() => setMatrix(false)}
              >
                {t("webAsse.liste")}
              </button>
              <button
                type="button"
                className="segment"
                aria-pressed={matrix}
                onClick={() => setMatrix(true)}
              >
                {t("webAsse.matrix")}
              </button>
            </fieldset>
            <Link className="asse-text-link" to="/" search={{ routinen: true }}>
              <IconClock size={16} /> {t("webAsse.routinen")}
            </Link>
          </div>
        )}
      </div>
      {!assets && (
        <p className="asse-notice" role={isError ? "alert" : "status"}>
          {isError
            ? t("webAsse.dieListeKonnteNicht")
            : t("webAsse.listeWirdGeladen")}
        </p>
      )}
      {assets?.length === 0 && (
        <EmptyState
          className="glass-tile rounded-[26px]"
          action={
            query || status ? (
              <Button
                onClick={() => {
                  setQuery("");
                  setStatus(null);
                }}
              >
                {t("webAsse.filterZuruecksetzen")}
              </Button>
            ) : (
              !adding && (
                <Button icon={<IconPlus />} onClick={() => setAdding(true)}>
                  {t(labels.create)}
                </Button>
              )
            )
          }
        >
          {query || status ? t("webAsse.zuDiesenFilternGibt") : t(labels.empty)}
        </EmptyState>
      )}
      {!!assets?.length &&
        (matrix ? (
          <LeverMatrix assets={assets} open={open} />
        ) : (
          <AssetRows assets={assets} kind={kind} open={open} />
        ))}
    </section>
  );
}

function InlineAsset({
  kind,
  close,
  open,
}: {
  kind: AssetKind;
  close: () => void;
  open: (id: string) => void;
}) {
  const t = useT();
  const { write, busy } = usePortfolioWrite();
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    field.current?.focus();
  }, []);
  return (
    <form
      className="asse-inline glass-tile"
      onSubmit={async (event) => {
        event.preventDefault();
        const title = formString(new FormData(event.currentTarget), "title");
        if (!title) return;
        const row = await write(
          "asset.create",
          { kind, title },
          t("webAsse.assetCreated", { kind: t(category[kind]) }),
        );
        if (row) {
          open(row.id);
          close();
        }
      }}
    >
      <Input
        ref={field}
        name="title"
        aria-label={t("webAsse.nameFuerDenEintrag", {
          value: t(category[kind]),
        })}
        placeholder={t("webAsse.benennen", { value: t(category[kind]) })}
        required
        maxLength={fieldLimits.assetTitle}
      />
      <Button variant="ghost" onClick={close}>
        {t("webAsse.abbrechen")}
      </Button>
      <Button variant="primary" type="submit" disabled={busy}>
        {t("webAsse.anlegen")}
      </Button>
    </form>
  );
}

function AssetRows({
  assets,
  kind,
  open,
}: {
  assets: Asset[];
  kind: AssetKind;
  open: (id: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const column =
    kind === "kontakt" ? t("webAsse.zuletztGesprochen") : t("webAsse.zustand");
  return (
    <div className="asse-table" data-kind={kind}>
      <div className="asse-row-head" aria-hidden="true">
        <span>{t(category[kind])}</span>
        <span>{column}</span>
        <span>{t("webAsse.wert")}</span>
        <span>{t("webAsse.aufwand")}</span>
        <span>{t("webAsse.sicherheit")}</span>
        <span />
      </div>
      {assets.map((asset) => (
        <button
          key={asset.id}
          type="button"
          className="asse-asset-row press"
          onClick={() => open(asset.id)}
        >
          <span className="asse-row-name">
            {kind === "kontakt" && (
              <span className="asse-initial" aria-hidden="true">
                {shortTitle(asset.title)}
              </span>
            )}
            <span className="min-w-0">
              <strong>{asset.title}</strong>
              {(asset.useFor || asset.summary || asset.expectedEffect) && (
                <small>
                  {asset.useFor || asset.summary || asset.expectedEffect}
                </small>
              )}
              {asset.agentWritten && <AgentMark />}
            </span>
          </span>
          <span className="asse-row-state">
            {kind === "kontakt" ? (
              asset.lastContact ? (
                formatDay(asset.lastContact, language)
              ) : (
                t("webAsse.keinDatum")
              )
            ) : (
              <AssetLabel asset={asset} />
            )}
          </span>
          <span className="asse-row-rating">
            <Rating label={t("webAsse.wert")} value={asset.value} />
          </span>
          <span className="asse-row-rating">
            <Rating label={t("webAsse.aufwand")} value={asset.effort} />
          </span>
          <span className="asse-row-rating">
            <Rating label={t("webAsse.sicherheit")} value={asset.confidence} />
          </span>
          <IconChevron className="asse-row-chevron" size={16} />
        </button>
      ))}
    </div>
  );
}

function LeverMatrix({
  assets,
  open,
}: {
  assets: Asset[];
  open: (id: string) => void;
}) {
  const t = useT();
  const [selected, setSelected] = useState<string>();
  const levels = [1, 2, 3, 4, 5];
  return (
    <div className="asse-matrix-frame glass-tile">
      <div className="asse-matrix">
        <span className="asse-axis-y">{t("webAsse.wert")}</span>
        {[...levels].reverse().map((value) => (
          <div className="asse-matrix-row" key={value}>
            <span className="asse-tick">{value}</span>
            {levels.map((effort) => {
              const key = `${value}-${effort}`;
              const entries = assets.filter(
                (asset) => asset.value === value && asset.effort === effort,
              );
              return (
                <div
                  key={effort}
                  className="asse-cell"
                  data-opportunity={(value >= 4 && effort <= 2) || undefined}
                >
                  {entries.length === 1 && (
                    <button
                      className="asse-cell-item press"
                      type="button"
                      aria-label={t("webAsse.wertAufwand", {
                        title: entries[0].title,
                        value,
                        effort,
                        value2:
                          entries[0].status === "automatisiert"
                            ? " · Automatisiert"
                            : "",
                      })}
                      title={entries[0].title}
                      onClick={() => open(entries[0].id)}
                    >
                      {entries[0].status === "automatisiert" && (
                        <span
                          className="asse-agent-dot"
                          role="img"
                          aria-label={t("webAsse.automatisiert")}
                        />
                      )}
                      <span className="asse-cell-name">{entries[0].title}</span>
                      <span className="asse-cell-short" aria-hidden="true">
                        {matrixMark(entries[0].title)}
                      </span>
                    </button>
                  )}
                  {entries.length > 1 && (
                    <button
                      className="asse-cell-item press"
                      type="button"
                      aria-pressed={selected === key}
                      onClick={() =>
                        setSelected(selected === key ? undefined : key)
                      }
                    >
                      {entries.some(
                        ({ status }) => status === "automatisiert",
                      ) && (
                        <span
                          className="asse-agent-dot"
                          role="img"
                          aria-label={t("webAsse.enthaeltAutomatisierteHebel")}
                        />
                      )}
                      <span>
                        {t("webAsse.hebel2", { length: entries.length })}
                        <span className="max-sm:hidden">
                          {" "}
                          {t("webAsse.anzeigen")}
                        </span>
                      </span>
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        ))}
        <div className="asse-matrix-row">
          <span />
          {levels.map((level) => (
            <span key={level} className="asse-tick">
              {level}
            </span>
          ))}
        </div>
        <span className="asse-axis-x">{t("webAsse.aufwand")}</span>
      </div>
      {selected && (
        <div className="asse-matrix-selection">
          {assets
            .filter(({ value, effort }) => `${value}-${effort}` === selected)
            .map((asset) => (
              <Button
                key={asset.id}
                className="max-w-full"
                onClick={() => open(asset.id)}
              >
                {asset.status === "automatisiert" && (
                  <span
                    className="asse-agent-dot"
                    role="img"
                    aria-label={t("webAsse.automatisiert")}
                  />
                )}
                <span className="truncate">{asset.title}</span>
              </Button>
            ))}
        </div>
      )}
      <ul className="asse-matrix-directory">
        {[...assets]
          .sort((a, b) => b.value - a.value || a.effort - b.effort)
          .map((asset) => (
            <li key={asset.id}>
              <button type="button" onClick={() => open(asset.id)}>
                <span className="asse-matrix-mark" aria-hidden="true">
                  {matrixMark(asset.title)}
                </span>
                <span>{asset.title}</span>
                {asset.status === "automatisiert" && (
                  <span
                    className="asse-agent-dot"
                    role="img"
                    aria-label={t("webAsse.automatisiert")}
                  />
                )}
              </button>
            </li>
          ))}
      </ul>
      {assets.some(({ status }) => status === "automatisiert") && (
        <div className="asse-matrix-legend">
          <span>
            <i className="asse-agent-dot" aria-hidden="true" />{" "}
            {t("webAsse.automatisiert")}
          </span>
        </div>
      )}
    </div>
  );
}

function matrixMark(title: string) {
  const initials = shortTitle(title.replace(/[-–]/g, " "));
  return initials.length > 1 ? initials : title.slice(0, 2).toUpperCase();
}
