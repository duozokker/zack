import { type Language, translator } from "@zack/i18n";
import { envFileText, parseEnvBlock } from "./env";
import { type Bundle, listNames } from "./model";
import { type Saved, type Step, saveSteps } from "./save";

/**
 * What the add-keys dialog shows and what its Save sends, as one object
 * that never changes: a paste or a drop makes a new draft, ticking a name
 * makes a copy. Values live here and in the write, nowhere else.
 */
export type Draft = Readonly<{
  id: number;
  /** The names of a pasted or dropped block; null while typing one key. */
  preview: Readonly<{
    names: readonly string[];
    invalid: readonly string[];
    empty: readonly string[];
    /** Names that exist already and get the new value. */
    replace: readonly string[];
  }> | null;
  values: ReadonlyMap<string, string>;
}>;

let drafts = 0;

/** The dialog as it opens: one key, typed into the masked field. */
export const blankDraft = (): Draft => ({
  id: ++drafts,
  preview: null,
  values: new Map(),
});

/** A draft of an `.env` block, or null when the text holds none. */
export function draftFrom(text: string): Draft | null {
  const { entries, invalid, empty } = parseEnvBlock(text);
  if (!entries.length && !invalid.length && !empty.length) return null;
  return {
    id: ++drafts,
    preview: { names: entries.map((e) => e.name), invalid, empty, replace: [] },
    values: new Map(entries.map((e) => [e.name, e.value])),
  };
}

/** The same draft with `name` ticked for replacing, or not. */
export const choose = (draft: Draft, name: string, on: boolean): Draft =>
  draft.preview
    ? {
        ...draft,
        preview: {
          ...draft.preview,
          replace: on
            ? [...draft.preview.replace, name]
            : draft.preview.replace.filter((n) => n !== name),
        },
      }
    : draft;

/** A dropped file as a draft, or the sentence saying why it is none. */
async function readDraft(file: File) {
  const text = await envFileText(file);
  if (text === null) return "fileDrop.unreadable" as const;
  return draftFrom(text) ?? ("fileDrop.noKeysInFile" as const);
}

/**
 * Only the newest read of a dropped file may become the draft; `stale`
 * (a paste, a Save, closing) drops every read still running.
 */
export function newestRead() {
  let turn = 0;
  return {
    stale: () => {
      turn++;
    },
    /** The file as a draft or a refusal; null when a newer step came first. */
    read: async (file: File) => {
      const mine = ++turn;
      const result = await readDraft(file);
      return mine === turn ? result : null;
    },
  };
}

/**
 * The add dialog. While its draft saves, nothing changes it, replaces it
 * or closes the dialog; the Save closes it on success and leaves all as
 * it was on failure.
 */
export type Adding = Readonly<{ shown: Draft | null; saving: boolean }>;

export const notAdding: Adding = { shown: null, saving: false };

export const open = (a: Adding): Adding =>
  a.shown ? a : { ...a, shown: blankDraft() };
export const dismiss = (a: Adding): Adding =>
  a.saving ? a : { ...a, shown: null };
/** A paste, a dropped file or "one key instead" replaces the draft. */
export const show = (a: Adding, next: Draft): Adding =>
  a.saving ? a : { ...a, shown: next };
export const tick = (a: Adding, name: string, on: boolean): Adding =>
  a.saving || !a.shown ? a : { ...a, shown: choose(a.shown, name, on) };
export const startSave = (a: Adding): Adding =>
  a.shown ? { ...a, saving: true } : a;
export const endSave = (a: Adding, saved: boolean): Adding =>
  saved ? notAdding : { ...a, saving: false };

/** Whether the collection holds a value for the name; a declared, empty slot does not. */
export const holds = (bundle: Bundle | undefined, name: string) =>
  !!bundle?.keys.some((k) => k.name === name && k.version > 0);

/** A step that only a save of this draft can skip. */
export const stepOf = (draft: Draft, step: Step): Step => ({
  ...step,
  id: `${draft.id}:${step.id}`,
});

export type Entry = { name: string; credential: string };

/** Where a block goes and how it gets there. */
export type Target = {
  bundle: string;
  /** Whether the collection has the name already. */
  has: (name: string) => boolean;
  /** Makes the collection; only when it is new. */
  create?: (names: string[]) => Promise<unknown>;
  write: (entries: Entry[], overwrite: boolean) => Promise<unknown>;
};

/** The names a save of the draft writes: new ones and those ticked. */
export const namesToWrite = (draft: Draft, has: (name: string) => boolean) =>
  draft.preview?.names.filter(
    (n) => !has(n) || draft.preview?.replace.includes(n),
  ) ?? [];

/**
 * Saves a block draft: new names are imported, ticked ones overwritten,
 * each with the value of this draft. `saved` remembers finished steps for
 * a retry of the same draft only. Returns the names written.
 */
export async function saveDraft(
  draft: Draft,
  target: Target,
  saved: Saved,
  language: Language,
) {
  const t = translator(language);
  const { bundle, has, create, write } = target;
  const fresh = draft.preview?.names.filter((n) => !has(n)) ?? [];
  const replaced = namesToWrite(draft, has).filter(has);
  if (!fresh.length && !replaced.length)
    throw new Error(t("webKeys.nothingToSave"));
  const entries = (names: string[]) =>
    names.map((name) => ({ name, credential: draft.values.get(name) ?? "" }));
  const steps: Step[] = [];
  if (create && fresh.length)
    steps.push({
      id: `create:${bundle}`,
      done: t("webKeys.sammlungAngelegt", { bundle }),
      run: () => create(fresh),
    });
  if (fresh.length)
    steps.push({
      id: `import:${bundle}:${fresh}`,
      done: t("webKeys.savedKeys", { names: listNames(fresh, language) }),
      run: () => write(entries(fresh), false),
    });
  // Existing names stay where they are; only their value changes.
  if (replaced.length)
    steps.push({
      id: `replace:${bundle}:${replaced}`,
      done: t("webKeys.replacedKeys", {
        names: listNames(replaced, language),
      }),
      run: () => write(entries(replaced), true),
    });
  await saveSteps(
    steps.map((step) => stepOf(draft, step)),
    saved,
    language,
  );
  return [...fresh, ...replaced];
}
