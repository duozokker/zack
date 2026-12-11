import { useQueryClient } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import {
  type ClipboardEvent,
  type FormEvent,
  useId,
  useRef,
  useState,
} from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, op } from "../lib/api";
import { playSound } from "../settings/sound";
import { useFileTaker } from "../shell/file-places";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, field, Input } from "../ui/Input";
import { toast } from "../ui/Toast";
import {
  type Adding,
  blankDraft,
  type Draft,
  dismiss,
  draftFrom,
  endSave,
  holds,
  namesToWrite,
  newestRead,
  notAdding,
  open,
  saveDraft,
  show,
  startSave,
  stepOf,
  tick,
} from "./draft";
import { bundleSlug, isEnvBlock, keyName, normalizeName } from "./env";
import {
  bundleLabel,
  listNames,
  type Overview,
  overviewQuery,
  storedNote,
} from "./model";
import { type Saved, saveSteps } from "./save";

const NEW = "\u0000new";

/** What a Save wrote: the key's name for a single key, else null. */
export type Wrote = Readonly<{ name: string | null; bundle: string }>;

/** The add dialog's state for the Keys page, with one reader for dropped files. */
export function useAddKeys(onSaved: (wrote: Wrote) => void) {
  const t = useT();
  const [adding, setAdding] = useState(notAdding);
  const [reads] = useState(newestRead);
  /** Every change stales the reads still running. */
  const act = (change: (a: Adding) => Adding) => {
    reads.stale();
    setAdding(change);
  };
  /** A dropped file becomes the draft, or `fail` says why not. */
  const drop = async (file: File, fail: (message: string) => void) => {
    if (adding.saving) {
      playSound("error");
      fail(t("fileDrop.keysSaving"));
      return;
    }
    const next = await reads.read(file);
    if (next === null) return;
    if (typeof next === "string") {
      playSound("error");
      fail(t(next));
      return;
    }
    playSound("drop");
    setAdding((a) => show(a, next));
  };
  return { adding, act, drop, onSaved };
}
type AddKeysState = ReturnType<typeof useAddKeys>;

/**
 * Adding keys: a name and a masked value, or a pasted or dropped .env block
 * that shows the names it found (never the values). Names that exist already
 * are listed as such and left alone unless their value should be replaced.
 */
export function AddKeys({
  keys,
  overview,
}: {
  keys: AddKeysState;
  overview: Overview;
}) {
  const t = useT();
  const draft = keys.adding.shown;
  return (
    <Dialog
      open={draft !== null}
      // While saving it stays open: Escape, the backdrop and Close do nothing.
      onOpenChange={(next) => keys.act(next ? open : dismiss)}
      className="[&:has(form[aria-busy=true])>div.absolute_button]:pointer-events-none [&:has(form[aria-busy=true])>div.absolute_button]:opacity-40"
      title={t("webKeys.schluesselHinzufuegen")}
      description={t("webKeys.nameUndWertEine")}
    >
      {draft && <Form draft={draft} keys={keys} overview={overview} />}
    </Dialog>
  );
}

function Form({
  draft,
  keys,
  overview: listed,
}: {
  draft: Draft;
  keys: AddKeysState;
  overview: Overview;
}) {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  // The overview as fetched after a failed Save; until that fetch works,
  // nothing can be saved on old data.
  const [fetched, setFetched] = useState<Overview | null>(null);
  const [unloaded, setUnloaded] = useState(false);
  const overview = fetched ?? listed;
  const own = overview.bundles.filter((b) => b.mine && !b.personal);
  const personal = overview.bundles.find((b) => b.mine && b.personal);
  const [name, setName] = useState("");
  const [hasValue, setHasValue] = useState(false);
  const [target, setTarget] = useState("");
  const [fresh, setFresh] = useState({ name: "", purpose: "" });
  const [error, setError] = useState<string | null>(null);
  const busy = keys.adding.saving;
  const value = useRef<HTMLInputElement>(null);
  const ids = useId();
  // What saves already did, by step of a draft, so a retry of that draft
  // continues where it stopped. Another draft never matches its steps.
  const saved = useRef<Saved>(new Map());
  const block = draft.preview;

  // A name is unique within its collection only: another project may have
  // its own DATABASE_URL. So only the chosen collection can already have it.
  const into =
    target === NEW
      ? undefined
      : target
        ? overview.bundles.find((b) => b.name === target)
        : personal;
  const holder = (key: string) => (holds(into, key) ? into : undefined);
  const holderOf = holder(name);

  /** A pasted block or "one key instead" replaces the whole draft. */
  const replace = (next: Draft) => {
    keys.act((a) => show(a, next));
    setError(null);
  };

  const onPaste = (
    event: ClipboardEvent<HTMLInputElement>,
    from: "name" | "value",
  ) => {
    const text = event.clipboardData.getData("text");
    const multi = /\n/.test(text.trim());
    if (!(multi || (from === "name" && isEnvBlock(text)))) return;
    const next = draftFrom(text);
    if (!next) return;
    event.preventDefault();
    replace(next);
  };

  // A dropped file goes where pasted text goes; its text is never kept.
  useFileTaker("add-keys", {
    take: ([dropped]) => {
      setError(null);
      void keys.drop(dropped, setError);
    },
  });

  /** The overview, fetched again; Save waits until this works. */
  const refresh = async () => {
    try {
      // Offline, the fetch fails at once instead of waiting for the network.
      setFetched(
        await client.query({
          ...overviewQuery,
          staleTime: 0,
          networkMode: "always",
        }),
      );
      setUnloaded(false);
    } catch {
      setUnloaded(true);
    }
  };

  const bundleName = async () => {
    // Always name the collection: the same name may live in several.
    if (target !== NEW) return target || "personal";
    const slug = bundleSlug(fresh.name);
    if (!slug) throw new Error(t("webKeys.missingCollectionName"));
    return slug;
  };
  const createBundle = async (slug: string, names: string[]) => {
    await op("key.create", {
      bundle: slug,
      purpose: fresh.purpose.trim() || fresh.name.trim(),
      variables: names,
    });
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || unloaded) return;
    // The draft on screen when Save was pressed; everything below is for
    // it, and nothing can change or replace it until the Save ends.
    const pressed = draft;
    keys.act(startSave);
    setError(null);
    let bundle = "";
    let wrote: Wrote | null = null;
    try {
      bundle = await bundleName();
      const create =
        target === NEW
          ? (names: string[]) => createBundle(bundle, names)
          : undefined;
      let key: string | null = null;
      let names: string[];
      if (pressed.preview) {
        names = await saveDraft(
          pressed,
          {
            bundle,
            has: (n) => !!holder(n),
            create,
            write: (entries, overwrite) =>
              op("key.import", {
                entries,
                bundle,
                ...(overwrite && { overwrite: true }),
              }),
          },
          saved.current,
          language,
        );
      } else {
        key = normalizeName(name);
        const input = value.current;
        if (!keyName.test(key)) throw new Error(t("webKeys.invalidKeyName"));
        if (!input?.value) throw new Error(t("webKeys.missingValue"));
        if (holderOf)
          throw new Error(
            t("webKeys.keyExistsElsewhere", {
              key,
              collection: bundleLabel(holderOf, language),
            }),
          );
        const one = key;
        const credential = input.value;
        await saveSteps(
          [
            ...(create
              ? [
                  {
                    id: `create:${bundle}`,
                    done: t("webKeys.sammlungAngelegt", { bundle }),
                    run: () => create([one]),
                  },
                ]
              : []),
            {
              id: `set:${bundle}:${one}`,
              done: t("webKeys.savedKeys", { names: one }),
              // Straight from the masked field to the server, never into React state.
              run: () => op("key.set", { name: one, bundle, credential }),
            },
          ].map((step) => stepOf(pressed, step)),
          saved.current,
          language,
        );
        input.value = "";
        names = [key];
      }
      toast(t("webKeys.savedKeysToast", { names: listNames(names, language) }));
      await client.invalidateQueries({ queryKey: ["op"] });
      wrote = {
        name: key,
        bundle: bundle === "personal" ? (personal?.name ?? "") : bundle,
      };
    } catch (failure) {
      setError(
        failure instanceof Error && !("code" in failure)
          ? failure.message
          : errorText(failure),
      );
      // A collection made before the failure is chosen from now on, and the
      // overview is fresh before the next Save decides what exists.
      if (madeCollection(pressed, bundle)) setTarget(bundle);
      await refresh();
    } finally {
      keys.act((a) => endSave(a, wrote !== null));
      if (wrote) keys.onSaved(wrote);
    }
  };
  const madeCollection = (pressed: Draft, bundle: string) =>
    target === NEW && saved.current.has(`${pressed.id}:create:${bundle}`);

  const writes = namesToWrite(draft, (n) => !!holder(n));
  const ready =
    !unloaded && (block ? writes.length > 0 : !!name.trim() && hasValue);

  return (
    <form
      onSubmit={submit}
      data-file-drop="add-keys"
      aria-busy={busy}
      className="flex flex-col gap-4 px-6 pt-4 pb-6"
    >
      {/* While its draft is saving, nothing in the form can change it. */}
      <fieldset disabled={busy} className="contents">
        {block ? (
          <div className="flex flex-col gap-2">
            <p className="text-body text-text-2">
              {block.names.length === 0
                ? t("webKeys.keineWerteGefunden")
                : block.names.length === 1
                  ? t("webKeys.text1NameGefundenDie")
                  : t("webKeys.namenGefundenDieWerte", {
                      length: block.names.length,
                    })}
            </p>
            {block.names.length > 0 && (
              <ul className="well flex max-h-[40vh] flex-col overflow-y-auto rounded-[14px] px-3.5 py-1.5">
                {block.names.map((entry) => {
                  const at = holder(entry);
                  return (
                    <li
                      key={entry}
                      className="flex min-h-10 items-center gap-3 border-b border-line py-1 last:border-0 max-sm:flex-wrap"
                    >
                      <span className="min-w-0 flex-1 font-mono [overflow-wrap:anywhere] text-[13.5px] text-text">
                        {entry}
                      </span>
                      {at ? (
                        <label className="flex shrink-0 items-center gap-2 text-meta text-text-2 max-sm:basis-full">
                          <input
                            type="checkbox"
                            className="size-[18px] accent-[var(--color-strom)]"
                            checked={block.replace.includes(entry)}
                            onChange={(event) =>
                              keys.act((a) =>
                                tick(a, entry, event.target.checked),
                              )
                            }
                          />
                          {t("webKeys.gibtEsSchonIn", {
                            bundleLabel: bundleLabel(at, language),
                          })}
                        </label>
                      ) : (
                        <span className="shrink-0 text-meta text-minze">
                          {t("webKeys.neu")}
                        </span>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
            {block.empty.length > 0 && (
              <p className="text-meta text-text-3">
                {t("webKeys.ohneWertUebersprungen", {
                  join: block.empty.join(", "),
                })}
              </p>
            )}
            {block.invalid.length > 0 && (
              <p className="text-meta text-text-3">
                {t("webKeys.uebersprungenNamenBestehenAus", {
                  join: block.invalid.join(", "),
                })}
              </p>
            )}
            <Button
              variant="ghost"
              size="sm"
              className="self-start"
              onClick={() => replace(blankDraft())}
            >
              {t("webKeys.dochNurEinenSchluessel")}
            </Button>
          </div>
        ) : (
          <>
            <div className="flex flex-col gap-1.5">
              <label
                htmlFor={`${ids}-name`}
                className="text-meta font-medium text-text-2"
              >
                {t("settings.name")}
              </label>
              <Input
                id={`${ids}-name`}
                autoFocus
                value={name}
                maxLength={80}
                spellCheck={false}
                autoComplete="off"
                autoCapitalize="characters"
                placeholder="SPEECH_API_KEY"
                onPaste={(event) => onPaste(event, "name")}
                onChange={(event) => {
                  setName(event.target.value);
                  setError(null);
                }}
                onBlur={() => setName((current) => normalizeName(current))}
                className="font-mono text-[14px] pointer-coarse:text-base"
              />
              {holderOf && (
                <span className="text-meta text-text-3">
                  {t("webKeys.gibtEsSchonIn2", {
                    normalizeName: normalizeName(name),
                    bundleLabel: bundleLabel(holderOf, language),
                  })}
                </span>
              )}
            </div>
            <div className="flex flex-col gap-1.5">
              <label
                htmlFor={`${ids}-value`}
                className="text-meta font-medium text-text-2"
              >
                {t("webKeys.wert")}
              </label>
              <Input
                id={`${ids}-value`}
                ref={value}
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                maxLength={fieldLimits.credential}
                placeholder={t("webKeys.wertEinfuegen")}
                onPaste={(event) => onPaste(event, "value")}
                onChange={(event) => {
                  setHasValue(!!event.target.value);
                  setError(null);
                }}
                className="font-mono text-[14px] pointer-coarse:text-base"
              />
              <span className="text-meta text-text-3">{t(storedNote)}</span>
            </div>
          </>
        )}
        <label className="flex flex-col gap-1.5">
          <span className="text-meta font-medium text-text-2">
            {t("webKeys.wo")}
          </span>
          <select
            className={cx(field, "select-field h-11")}
            value={target}
            onChange={(event) => setTarget(event.target.value)}
          >
            <option value="">{t("webKeys.nurFuerDich")}</option>
            {own.map((b) => (
              <option key={b.name} value={b.name}>
                {t("webKeys.sammlung")} {b.name}
              </option>
            ))}
            <option value={NEW}>{t("webKeys.neueSammlungFuerDas")}</option>
          </select>
          <span className="text-meta text-text-3">
            {target === ""
              ? t("webKeys.nurDuSiehstIhn")
              : target === NEW
                ? t("webKeys.eineSammlungTeilstDu")
                : t("webKeys.nutzenDuerfenWerZugriff", { target })}
          </span>
        </label>
        {target === NEW && (
          <div className="flex gap-2 max-sm:flex-col">
            <Input
              value={fresh.name}
              maxLength={fieldLimits.slug}
              placeholder={t("webKeys.nameZBStaging")}
              aria-label={t("webKeys.nameDerNeuenSammlung")}
              onChange={(event) =>
                setFresh((f) => ({ ...f, name: event.target.value }))
              }
              className="pointer-coarse:text-base sm:max-w-[40%]"
            />
            <Input
              value={fresh.purpose}
              maxLength={fieldLimits.keyPurpose}
              placeholder={t("webKeys.wofuerZBSprach")}
              aria-label={t("webKeys.wofuerDieSammlungIst")}
              onChange={(event) =>
                setFresh((f) => ({ ...f, purpose: event.target.value }))
              }
              className="min-w-0 flex-1 pointer-coarse:text-base"
            />
          </div>
        )}
      </fieldset>
      <FieldMessage>{error}</FieldMessage>
      {unloaded && (
        <div
          role="alert"
          className="flex items-center gap-3 text-meta text-text-2"
        >
          {t("webKeys.overviewUnloaded")}
          <Button variant="ghost" size="sm" onClick={() => void refresh()}>
            {t("capture.tryAgain")}
          </Button>
        </div>
      )}
      <div className="flex justify-end">
        <Button type="submit" variant="primary" disabled={!ready || busy}>
          {block
            ? t("webKeys.saveCount", { count: writes.length })
            : t("settings.save")}
        </Button>
      </div>
    </form>
  );
}
