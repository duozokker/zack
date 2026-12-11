import { useQuery } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import { Fragment, useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { useMe } from "../shell/data";
import { useFileTaker } from "../shell/file-places";
import { PageColumn, PageHeader } from "../shell/PageHeader";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import {
  IconChevron,
  IconClose,
  IconKey,
  IconPlus,
  IconSearch,
  IconSettings,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { toast } from "../ui/Toast";
import { AddKeys, useAddKeys } from "./AddKeys";
import { open as openAdding } from "./draft";
import { BundleSheet, KeySheet } from "./KeySheet";
import {
  accessWords,
  ago,
  type Bundle,
  bundleLabel,
  filterBundles,
  grantee,
  KEY_COLLAPSE_THRESHOLD,
  type KeyRow,
  liveBundles,
  nextGrantEnd,
  overviewQuery,
  until,
} from "./model";
import { WaitingKeys } from "./WaitingKeys";

type Open =
  | { kind: "key"; bundle: string; name: string }
  | { kind: "bundle"; bundle: string }
  | null;

/**
 * The team's keys: one group per collection, a row per key. With more than a
 * handful of collections each collection starts as one compact row and opens
 * on click; the search field filters by collection name, purpose, key name and
 * service alias and opens matching collections with their matching keys.
 */
export function KeysPage() {
  const t = useT();
  const me = useMe();
  const { data, isError } = useQuery(overviewQuery);
  // A dropped .env file opens the add dialog as if its text had been pasted.
  // A Save closes the dialog and shows where the keys went.
  const keys = useAddKeys(({ name, bundle }) => {
    if (bundle) setExpanded((prev) => new Set(prev).add(bundle));
    if (name) setOpen({ kind: "key", bundle, name });
  });
  useFileTaker("page", {
    hint: {
      icon: <IconKey size={26} className="text-strom" />,
      title: t("fileDrop.keysTitle"),
      detail: t("fileDrop.keysDetail"),
    },
    take: ([file]) => void keys.drop(file, (message) => toast.error(message)),
  });
  const [open, setOpen] = useState<Open>(null);
  const [query, setQuery] = useState("");
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [searchClosed, setSearchClosed] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  // A grant stops showing as running the moment it ends.
  const [now, setNow] = useState(() => new Date());
  const wait = nextGrantEnd(data?.bundles ?? [], now);
  useEffect(() => {
    if (wait === null) return;
    const timer = setTimeout(() => setNow(new Date()), wait + 250);
    return () => clearTimeout(timer);
  }, [wait]);
  const bundles = liveBundles(data?.bundles ?? [], now)
    .filter((b) => b.keys.length || (b.mine && !b.personal))
    // Shared bundles first, then the person's own keys.
    .toSorted(
      (a, b) =>
        Number(a.personal) - Number(b.personal) ||
        a.name.localeCompare(b.name, "de"),
    );
  const count = bundles.reduce((sum, b) => sum + b.keys.length, 0);
  const live = bundles.reduce((sum, b) => sum + b.grants.length, 0);
  const compact = bundles.length > KEY_COLLAPSE_THRESHOLD;
  const trimmed = query.trim();
  const searching = trimmed.length > 0;
  const filtered = filterBundles(bundles, trimmed);
  const matchedKeys = filtered.reduce((sum, item) => sum + item.keys.length, 0);

  useShortcut(
    "search",
    () => {
      searchRef.current?.focus();
    },
    { enabled: bundles.length > 0 },
  );

  const updateQuery = (next: string) => {
    setQuery(next);
    setSearchClosed(new Set());
  };
  const toggleBundle = (name: string) => {
    if (searching) {
      setSearchClosed((prev) => {
        const next = new Set(prev);
        if (next.has(name)) next.delete(name);
        else next.add(name);
        return next;
      });
      return;
    }
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  };

  const openBundle = bundles.find((b) => open && b.name === open.bundle) as
    | Bundle
    | undefined;
  const openKey =
    open?.kind === "key"
      ? openBundle?.keys.find((k) => k.name === open.name)
      : undefined;

  const meta = count
    ? `${compact ? t("webKeys.collectionsCount", { count: bundles.length }) : ""}${t("webKeys.schluessel3", { matchedKeys: count })}${live ? t("webKeys.activeApprovalCount", { count: live }) : ""}`
    : t("webKeys.apiSchluesselUndTokens");

  return (
    <PageColumn>
      <PageHeader
        title={t("webKeys.keysHeading")}
        meta={meta}
        actions={
          count > 0 && (
            <Button icon={<IconPlus />} onClick={() => keys.act(openAdding)}>
              {t("webKeys.hinzufuegen")}
            </Button>
          )
        }
      />
      <WaitingKeys />
      {isError && (
        <p role="alert" className="text-body text-text-2">
          {t("webKeys.dieSchluesselKonntenNicht")}
        </p>
      )}
      {data && !count && (
        <EmptyState
          className="min-h-[40vh]"
          hint={t("webKeys.hierLiegenApiSchluessel")}
          action={
            <Button variant="primary" onClick={() => keys.act(openAdding)}>
              {t("webKeys.erstenSchluesselHinzufuegen")}
            </Button>
          }
        >
          {t("webKeys.nochKeineSchluessel")}
        </EmptyState>
      )}
      {bundles.length > 0 && (
        <div className="mb-5">
          <label className="well group/search flex h-11 w-full items-center gap-2.5 rounded-full px-3.5 text-text-2 transition-shadow duration-150 focus-within:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_4px_rgb(111_157_255/0.22)]">
            <IconSearch size={15} className="shrink-0 text-text-3" />
            <input
              ref={searchRef}
              type="search"
              enterKeyHint="search"
              value={query}
              maxLength={fieldLimits.keyQuery}
              aria-label={t("webKeys.schluesselUndSammlungenDurchsuchen")}
              placeholder={t("webKeys.sammlungSchluesselOderDienst")}
              onChange={(event) => updateQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault();
                  event.stopPropagation();
                  if (query) updateQuery("");
                  else event.currentTarget.blur();
                } else if (event.key === "ArrowDown") {
                  const first = listRef.current?.querySelector<HTMLElement>(
                    "button:not([disabled])",
                  );
                  if (first) {
                    event.preventDefault();
                    first.focus();
                  }
                }
              }}
              className="min-w-0 flex-1 bg-transparent text-body text-text outline-none placeholder:text-text-3 max-sm:text-[16px] [&::-webkit-search-cancel-button]:hidden"
            />
            {query ? (
              <button
                type="button"
                aria-label={t("webKeys.sucheLeeren")}
                onClick={() => {
                  updateQuery("");
                  searchRef.current?.focus();
                }}
                className="press flex size-7 shrink-0 items-center justify-center rounded-full text-text-3 outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid"
              >
                <IconClose size={14} />
              </button>
            ) : (
              <Kbd
                shortcut="search"
                className="group-focus-within/search:hidden"
              />
            )}
          </label>
          {searching && filtered.length > 0 && (
            <p
              role="status"
              className="mt-2.5 px-1 text-meta text-text-3 tabular"
            >
              {t("webKeys.searchCollections", { count: filtered.length })} ·{" "}
              {t("webKeys.schluessel3", { matchedKeys })}
            </p>
          )}
        </div>
      )}
      {searching && filtered.length === 0 ? (
        <div className="flex flex-col items-center gap-3 py-12 text-center">
          <p className="text-body text-text-2">
            {t("webKeys.keineTrefferFuer", { trimmed })}
          </p>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              updateQuery("");
              searchRef.current?.focus();
            }}
          >
            {t("webKeys.sucheLeeren")}
          </Button>
        </div>
      ) : compact ? (
        <div
          ref={listRef}
          data-keys-list
          className="flex flex-col divide-y divide-line/50"
        >
          {filtered.map(({ bundle, keys, headerMatched }) => (
            <CompactBundleGroup
              key={bundle.name}
              bundle={bundle}
              keys={keys}
              me={me.id}
              open={
                searching
                  ? !searchClosed.has(bundle.name)
                  : expanded.has(bundle.name)
              }
              filtered={searching && !headerMatched}
              onToggle={() => toggleBundle(bundle.name)}
              onOpenKey={(name) =>
                setOpen({ kind: "key", bundle: bundle.name, name })
              }
              onOpenBundle={() =>
                setOpen({ kind: "bundle", bundle: bundle.name })
              }
            />
          ))}
        </div>
      ) : (
        <div ref={listRef} data-keys-list className="flex flex-col gap-8">
          {filtered.map(({ bundle, keys }) => (
            <BundleGroup
              key={bundle.name}
              bundle={bundle}
              keys={keys}
              me={me.id}
              onOpenKey={(name) =>
                setOpen({ kind: "key", bundle: bundle.name, name })
              }
              onOpenBundle={() =>
                setOpen({ kind: "bundle", bundle: bundle.name })
              }
            />
          ))}
        </div>
      )}
      {data && <AddKeys keys={keys} overview={data} />}
      {data && (
        <KeySheet
          overview={data}
          bundle={open?.kind === "key" ? openBundle : undefined}
          entry={openKey}
          onClose={() => setOpen(null)}
          onOpenBundle={(name) => setOpen({ kind: "bundle", bundle: name })}
          onMoved={(name, bundle) => setOpen({ kind: "key", bundle, name })}
        />
      )}
      {data && (
        <BundleSheet
          overview={data}
          bundle={open?.kind === "bundle" ? openBundle : undefined}
          onClose={() => setOpen(null)}
          onOpenKey={(bundle, name) => setOpen({ kind: "key", bundle, name })}
        />
      )}
    </PageColumn>
  );
}

function CompactBundleGroup({
  bundle,
  keys,
  me,
  open,
  filtered,
  onToggle,
  onOpenKey,
  onOpenBundle,
}: {
  bundle: Bundle;
  keys: KeyRow[];
  me: string;
  open: boolean;
  filtered: boolean;
  onToggle: () => void;
  onOpenKey: (name: string) => void;
  onOpenBundle: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const who = accessWords(bundle, me, language);
  const accessLine = bundle.personal
    ? t("webKeys.nurDuUndDeine")
    : [
        bundle.purpose,
        t("webKeys.nutzenDuerfen", {
          join: who.join(", "),
          value: bundle.alwaysAsk ? ` ${t("webKeys.alwaysAskSuffix")}` : "",
        }),
      ]
        .filter(Boolean)
        .join(" · ");
  const live = bundle.grants.length;
  const countLabel =
    filtered && keys.length !== bundle.keys.length
      ? t("webKeys.filteredKeyCount", {
          shown: keys.length,
          total: bundle.keys.length,
        })
      : t("webKeys.schluessel3", { matchedKeys: bundle.keys.length });

  return (
    <section aria-label={bundleLabel(bundle, language)} className="py-0.5">
      <div className="flex items-center gap-1">
        <button
          type="button"
          aria-expanded={open}
          onClick={onToggle}
          className="press flex min-h-13 min-w-0 flex-1 items-center gap-3 rounded-[12px] px-2.5 py-2 text-left outline-none transition-colors duration-150 hover-fine:bg-fill-1 focus-visible:outline-solid max-sm:flex-wrap max-sm:gap-y-1"
        >
          <IconChevron
            size={14}
            className={cx(
              "shrink-0 text-text-3 transition-transform duration-150",
              open && "rotate-90 text-text-2",
            )}
          />
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="min-w-0 truncate text-[14.5px] font-medium text-text">
              {bundleLabel(bundle, language)}
            </span>
            <span className="truncate text-meta text-text-3">{accessLine}</span>
          </span>
          <span className="flex shrink-0 items-center gap-3 max-sm:basis-full max-sm:pl-[26px]">
            {live > 0 && (
              <span className="inline-flex items-center gap-1.5 text-meta text-text-2 tabular">
                <span
                  aria-hidden="true"
                  className="size-1.5 rounded-full bg-strom shadow-[0_0_8px_rgb(111_157_255/0.8)]"
                />
                {live}{" "}
                {live === 1 ? t("webKeys.freigabe") : t("webKeys.freigaben")}
              </span>
            )}
            <span className="min-w-[82px] text-right text-meta text-text-3 tabular max-sm:min-w-0 max-sm:text-left">
              {countLabel}
            </span>
          </span>
        </button>
        <Button
          variant="ghost"
          size="sm"
          square
          aria-label={t("webKeys.sammlungVerwalten", {
            bundleLabel: bundleLabel(bundle, language),
          })}
          icon={<IconSettings size={14} />}
          onClick={onOpenBundle}
          className="shrink-0 text-text-3 hover-fine:text-text"
        />
      </div>
      {open &&
        (keys.length ? (
          <ul className="mb-2 ml-4 flex flex-col border-l border-line pl-2">
            {keys.map((entry) => (
              <KeyLine
                key={entry.name}
                entry={entry}
                bundle={bundle}
                me={me}
                onOpen={() => onOpenKey(entry.name)}
              />
            ))}
          </ul>
        ) : (
          <p className="mb-2 ml-4 border-l border-line py-1.5 pl-5 text-meta text-text-3">
            {t("webKeys.nochLeerBeimHinzufuegen")}
          </p>
        ))}
    </section>
  );
}

function BundleGroup({
  bundle,
  keys,
  me,
  onOpenKey,
  onOpenBundle,
}: {
  bundle: Bundle;
  keys: KeyRow[];
  me: string;
  onOpenKey: (name: string) => void;
  onOpenBundle: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const who = accessWords(bundle, me, language);
  return (
    <section aria-label={bundleLabel(bundle, language)}>
      <button
        type="button"
        onClick={onOpenBundle}
        className="group flex w-full min-w-0 flex-col items-start rounded-[10px] px-3 pb-2 text-left outline-none focus-visible:outline-solid"
      >
        <span className="flex w-full items-baseline gap-2">
          <span className="min-w-0 [overflow-wrap:anywhere] text-eyebrow font-semibold text-text-2 group-hover:text-text">
            {bundleLabel(bundle, language)}
          </span>
          <span className="text-eyebrow text-text-3 tabular">
            {keys.length === bundle.keys.length
              ? bundle.keys.length
              : `${keys.length}/${bundle.keys.length}`}
          </span>
        </span>
        {!bundle.personal && bundle.purpose && (
          <span className="line-clamp-2 text-meta text-text-3">
            {bundle.purpose}
          </span>
        )}
        <span className="text-meta text-text-3">
          {bundle.personal
            ? t("webKeys.nurDuUndDeine")
            : t("webKeys.nutzenDuerfen", {
                join: who.join(", "),
                value: bundle.alwaysAsk
                  ? ` ${t("webKeys.alwaysAskSuffix")}`
                  : "",
              })}
        </span>
      </button>
      {keys.length ? (
        <ul className="flex flex-col">
          {keys.map((entry) => (
            <KeyLine
              key={entry.name}
              entry={entry}
              bundle={bundle}
              me={me}
              onOpen={() => onOpenKey(entry.name)}
            />
          ))}
        </ul>
      ) : (
        <p className="px-3 text-meta text-text-3">
          {t("webKeys.nochLeerBeimHinzufuegen")}
        </p>
      )}
    </section>
  );
}

function KeyLine({
  entry,
  bundle,
  me,
  onOpen,
}: {
  entry: KeyRow;
  bundle: Bundle;
  me: string;
  onOpen: () => void;
}) {
  const language = useLanguage();
  const t = useT();
  const grants = bundle.grants.filter((g) => g.names.includes(entry.name));
  const next = grants[0];
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        className="press flex min-h-12 w-full min-w-0 items-center gap-3 rounded-[14px] px-3 py-2 text-left outline-none transition-colors duration-150 hover-fine:bg-fill-1 focus-visible:outline-solid max-sm:flex-wrap max-sm:gap-y-0.5"
      >
        <IconKey size={14} className="shrink-0 text-text-3" />
        <span className="min-w-0 flex-1 font-mono [overflow-wrap:anywhere] text-[14px] text-text">
          <KeyName name={entry.name} />
          {entry.services.length > 0 && (
            <span className="ml-2 font-sans text-meta text-text-3">
              {entry.services.join(", ")}
            </span>
          )}
        </span>
        <span
          className={cx(
            "shrink-0 text-meta tabular max-sm:basis-full max-sm:pl-[26px]",
            next ? "text-text-2" : "text-text-3",
          )}
          suppressHydrationWarning
        >
          {next ? (
            <>
              <span
                aria-hidden="true"
                className="mr-1.5 inline-block size-1.5 -translate-y-px rounded-full bg-strom shadow-[0_0_8px_rgb(111_157_255/0.8)]"
              />
              {t("webKeys.bis2", { grantee: grantee(next, me, language) })}{" "}
              {until(next.until ?? "", undefined, language)}
              {grants.length > 1 && ` · +${grants.length - 1}`}
            </>
          ) : entry.changedAt ? (
            t("webKeys.geaendert2", { ago: ago(entry.changedAt, language) })
          ) : (
            t("webKeys.nochKeinWert")
          )}
        </span>
      </button>
    </li>
  );
}

/** A key name that may wrap after its underscores, so a long name keeps its ending in view. */
function KeyName({ name }: { name: string }) {
  return name.split("_").map((part, i) =>
    i ? (
      // biome-ignore lint/suspicious/noArrayIndexKey: parts of one fixed name
      <Fragment key={i}>
        _<wbr />
        {part}
      </Fragment>
    ) : (
      part
    ),
  );
}
