import { useBlocker } from "@tanstack/react-router";
import {
  type KeyboardEvent,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useLanguage, useT } from "../../i18n";
import { errorText } from "../../lib/api";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dialog } from "../../ui/Dialog";
import { FieldMessage, Textarea } from "../../ui/Input";
import { toast } from "../../ui/Toast";

/** The text to write, or null: nothing changed, or a title left empty. */
export function pendingText(text: string, base: string, multiline: boolean) {
  const next = multiline ? text.trim() : text.replace(/\s+/g, " ").trim();
  if (text === base || next === base.trim() || (!multiline && !next))
    return null;
  return next;
}

/**
 * `base`: the server's value; `draft`: what is in the field; `edited`: the
 * person changed it, and that is not saved yet. A clean field (not edited,
 * nothing on its way) follows the server; only an edited one is written.
 */
type Field = {
  base: string;
  draft: string;
  edited: boolean;
  multiline: boolean;
  error: unknown;
  save: (text: string) => Promise<unknown>;
  writing?: { text: string; done: Promise<boolean> };
  followUp?: Promise<boolean>;
};
type Own = Pick<Field, "multiline" | "save">;
/** A field with nothing of its own on the way. */
const idle = {
  edited: false,
  error: null,
  writing: undefined,
  followUp: undefined,
};
const clean = (field: Field) => !field.edited && !field.writing;

/**
 * A panel's text fields and its one leave guard. One write at a time per
 * field; leaving waits for them, and asks (stay, or discard and leave) when
 * one fails or the person tries again. A discard bumps `generation`: nothing
 * on its way touches a field or writes after it.
 */
export function textFields(failed: (error: unknown) => void) {
  const fields = new Map<string, Field>();
  const listeners = new Set<() => void>();
  let version = 0;
  let generation = 0;
  let attempt = 0;
  let waiting = false;
  let asking: { reason: unknown; answer: (stay: boolean) => void } | null =
    null;
  const changed = () => {
    version++;
    for (const listener of listeners) listener();
  };
  const set = (field: Field, patch: Partial<Field>) => {
    Object.assign(field, patch);
    changed();
  };
  const write = (field: Field, text: string) => {
    const at = generation;
    const from = field.base;
    const done = field.save(text).then(
      () => {
        if (at !== generation) return false;
        const edited = pendingText(field.draft, text, field.multiline) !== null;
        // A third value received meanwhile is newer than this answer: it stays,
        // and a draft with nothing further typed follows it.
        const newer = field.base !== from && field.base !== text;
        const base = newer ? field.base : text;
        const draft = newer && !edited ? base : field.draft;
        set(field, { base, draft, edited, error: null, writing: undefined });
        return true;
      },
      (error: unknown) => {
        if (at !== generation) return false;
        set(field, { error, writing: undefined });
        failed(error);
        return false;
      },
    );
    field.writing = { text, done };
    return done;
  };
  const flush = (field?: Field): Promise<boolean> => {
    if (!field) return Promise.resolve(true);
    const pending = () => pendingText(field.draft, field.base, field.multiline);
    const { writing } = field;
    if (writing && writing.text === pending()) return writing.done;
    if (writing) {
      const at = generation;
      field.followUp ??= writing.done.then((ok) => {
        field.followUp = undefined;
        if (at !== generation) return false;
        // Still the text that just got its answer: no second request for it.
        const same = pendingText(field.draft, writing.text, field.multiline);
        return same === null ? ok : flush(field);
      });
      return field.followUp;
    }
    const text = pending();
    if (field.edited && text !== null) return write(field, text);
    // Nothing to write: back to what the server has (an emptied title, too).
    if (field.edited) set(field, { ...idle, draft: field.base });
    return Promise.resolve(true);
  };
  const ask = (reason: unknown) =>
    new Promise<boolean>((answer) => {
      asking?.answer(true);
      asking = { reason, answer };
      changed();
    });
  const answer = (stay: boolean) => {
    asking?.answer(stay);
    asking = null;
    changed();
  };
  const each = () => [...fields.values()];
  const edited = () => !each().every(clean);
  return {
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    version: () => version,
    /** The field called `name`, keeping the latest `save`. */
    field(name: string, value: string, own: Own) {
      const field = fields.get(name) ?? { ...idle, base: value, draft: value };
      fields.set(name, Object.assign(field, own));
      return fields.get(name) as Field;
    },
    /** A value from the server: `base` follows it, a clean draft too. */
    receive(name: string, value: string) {
      const field = fields.get(name);
      if (field)
        set(
          field,
          clean(field) ? { base: value, draft: value } : { base: value },
        );
    },
    type: (name: string, draft: string) =>
      set(fields.get(name) as Field, { draft, edited: true, error: null }),
    flush: (name: string) => flush(fields.get(name)),
    edited,
    /** True keeps the panel open. */
    async leave() {
      if (!edited()) return false;
      const mine = ++attempt;
      // Still waiting for the server: ask now, nobody waits behind it.
      if (waiting || asking) return ask(null);
      waiting = true;
      // Decided when letting go: text typed while waiting is saved, too.
      let saved = true;
      while (saved && mine === attempt && edited())
        saved = (await Promise.all(each().map(flush))).every(Boolean);
      waiting = false;
      if (mine !== attempt) return true; // a later attempt asked: its answer counts
      return saved ? false : ask(each().find((field) => field.error)?.error);
    },
    asking: () => asking,
    stay: () => answer(true),
    discard() {
      generation++;
      for (const field of each()) set(field, { ...idle, draft: field.base });
      answer(false);
    },
  };
}
export type TextFields = ReturnType<typeof textFields>;

/**
 * One leave guard for a panel's text fields: closing it, another task, a
 * route change and browser Back all go through it. Render `dialog` once.
 */
export function useTextFields() {
  const t = useT();
  const language = useLanguage();
  // In the language of the moment a save fails.
  const say = useRef<(error: unknown) => string>(null);
  say.current = (error) =>
    t("webTasks.notSaved", { reason: errorText(error, language) });
  const [fields] = useState(() =>
    textFields((error) => toast.error(say.current?.(error))),
  );
  useSyncExternalStore(fields.subscribe, fields.version, fields.version);
  // The text field and caret last left: when the dialog takes the focus, or a
  // click on Close took it first. Stay puts them back.
  const back = useRef<() => void>(null);
  useEffect(() => {
    const left = ({ target }: FocusEvent) => {
      if (!(target instanceof HTMLTextAreaElement)) return;
      const { selectionStart, selectionEnd } = target;
      back.current = () => {
        target.focus();
        target.setSelectionRange(selectionStart, selectionEnd);
      };
    };
    document.addEventListener("focusout", left);
    return () => document.removeEventListener("focusout", left);
  }, []);
  useBlocker({
    shouldBlockFn: fields.leave,
    enableBeforeUnload: fields.edited,
  });
  const stayButton = useRef<HTMLButtonElement>(null);
  const asking = fields.asking();
  const stay = () => {
    fields.stay();
    requestAnimationFrame(() => back.current?.());
  };
  const dialog = (
    <Dialog
      open={asking !== null}
      onOpenChange={(open) => !open && stay()}
      title={t("webTasks.notSavedTitle")}
      description={
        asking?.reason
          ? errorText(asking.reason, language)
          : t("webTasks.stillSaving")
      }
      initialFocus={stayButton}
    >
      <div className="flex flex-wrap justify-end gap-2 px-6 pt-5 pb-6">
        <Button variant="danger" onClick={fields.discard}>
          {t("webTasks.discardAndLeave")}
        </Button>
        <Button ref={stayButton} variant="primary" onClick={stay}>
          {t("webTasks.stayAndKeep")}
        </Button>
      </div>
    </Dialog>
  );
  return { fields, dialog };
}

/**
 * Text edited in place. Leaving the field saves it: blur, Escape, Enter
 * (title) or Ctrl+Enter (body); a second Escape closes the panel. A failed
 * save shows why under the field and puts the caret back.
 */
export function InlineText({
  fields,
  name,
  value,
  onSave,
  placeholder,
  multiline = false,
  label,
  className,
}: {
  fields: TextFields;
  name: string;
  value: string;
  onSave: (next: string) => Promise<unknown>;
  placeholder: string;
  multiline?: boolean;
  label: string;
  className?: string;
}) {
  const language = useLanguage();
  const field = fields.field(name, value, { multiline, save: onSave });
  useSyncExternalStore(fields.subscribe, fields.version, fields.version);
  useEffect(() => fields.receive(name, value), [fields, name, value]);
  const input = useRef<HTMLTextAreaElement>(null);

  const leave = async () => {
    // The dialog took the focus: the choice is there, not another write.
    if (fields.asking()) return;
    const saved = await fields.flush(name);
    // Not when the person went on to another control meanwhile.
    if (!saved && document.activeElement === document.body)
      input.current?.focus();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const { key, metaKey, ctrlKey, nativeEvent } = event;
    // Over a failed save, Escape goes on to the panel's guard, which asks.
    if (nativeEvent.isComposing || (key === "Escape" && field.error)) return;
    // The first Escape only leaves the field; the panel stays open.
    if (key === "Escape") event.stopPropagation();
    else if (key === "Enter" && (!multiline || metaKey || ctrlKey))
      event.preventDefault();
    else return;
    event.currentTarget.blur();
  };

  const error = field.error ? errorText(field.error, language) : null;
  const id = `${label.replace(/\W/g, "")}-error`;
  return (
    <div>
      <Textarea
        ref={input}
        bare
        data-own-size={multiline ? undefined : ""}
        aria-label={label}
        aria-invalid={!!error}
        aria-describedby={error ? id : undefined}
        placeholder={placeholder}
        value={field.draft}
        onChange={(event) => fields.type(name, event.target.value)}
        onBlur={leave}
        onKeyDown={onKeyDown}
        className={cx(
          "-mx-2 w-[calc(100%+16px)] rounded-control px-2 py-1 transition-colors duration-150 hover-fine:bg-fill-1 focus:bg-fill-1",
          className,
        )}
      />
      <FieldMessage id={id}>{error}</FieldMessage>
    </div>
  );
}
