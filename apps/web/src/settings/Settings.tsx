import { useQueryClient } from "@tanstack/react-query";
import { Link, useRouter, useSearch } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { languageNames, languages } from "@zack/i18n";
import { type FormEvent, useCallback, useEffect, useId, useState } from "react";
import { clearLanguageOverride, type PlainKey, useT } from "../i18n";
import { errorText, op, opKey } from "../lib/api";
import { useSignOut } from "../lib/auth-client";
import { shellQueries, useMe } from "../shell/data";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input } from "../ui/Input";
import { IconChevron, IconLogout } from "../ui/icons";
import { toast } from "../ui/Toast";
import { Areas } from "./Areas";
import { type Look, looks, setLook, useLook } from "./look";
import { PushSettings } from "./PushSettings";
import { setPref, usePrefs } from "./prefs";
import { playSound, unlockSoundFromGesture } from "./sound";
import { Toggle } from "./Toggle";
import { VersionLine } from "./VersionLine";

/** The server's rule for handles (`slug` in packages/core). */
export const handlePattern = /^[a-z0-9][a-z0-9-]{0,79}$/;
export const handleRule = "settings.handleRule" satisfies PlainKey;

const lookLabels = {
  glut: "settings.lookGlut",
  dark: "settings.lookDark",
  light: "settings.lookLight",
} as const satisfies Record<Look, PlainKey>;

declare module "@tanstack/react-router" {
  interface HistoryState {
    settingsPushed?: true;
  }
}

let requestOpen: (() => void) | undefined;

/** Opens Settings from the rail, command palette, or an Inbox action. */
export const openSettings = () => requestOpen?.();

function useSetSettingsOpen() {
  const router = useRouter();
  return useCallback(
    (open: boolean) => {
      if (open && router.latestLocation.search.settings === true) return;
      if (!open && router.history.location.state.settingsPushed) {
        router.history.back();
        return;
      }

      void router.navigate({
        to: ".",
        search: (previous) => ({
          ...previous,
          settings: open ? true : undefined,
        }),
        hash: true,
        state: (previous) => ({
          ...previous,
          settingsPushed: open ? true : undefined,
        }),
        replace: !open,
        resetScroll: false,
      });
    },
    [router],
  );
}

/** Settings: name and handle (stored on the actor), look and sounds (this device), push, sign out. */
export function SettingsDialog() {
  const t = useT();
  const isOpen = useSearch({
    strict: false,
    select: (search) => search.settings === true,
  });
  const setOpen = useSetSettingsOpen();
  useEffect(() => {
    requestOpen = () => setOpen(true);
    return () => {
      requestOpen = undefined;
    };
  }, [setOpen]);
  return (
    <Dialog
      open={isOpen}
      onOpenChange={setOpen}
      title={t("settings.title")}
      className="w-[min(460px,calc(100vw-32px))]"
    >
      {isOpen && (
        <>
          <OwnerAreas />
          <SettingsForm close={() => setOpen(false)} />
        </>
      )}
    </Dialog>
  );
}

function OwnerAreas() {
  const me = useMe();
  return me.kind === "human" && me.role === "owner" ? (
    <div className="px-6 pt-5">
      <Areas />
    </div>
  ) : null;
}

function SettingsForm({ close }: { close: () => void }) {
  const t = useT();
  const me = useMe();
  const client = useQueryClient();
  const signOut = useSignOut();
  const prefs = usePrefs();
  const look = useLook();
  const [name, setName] = useState(me.name);
  const [handle, setHandle] = useState(me.handle);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const nameId = useId();
  const handleId = useId();
  const errorId = useId();
  const dirty = name.trim() !== me.name || handle.trim() !== me.handle;

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (!dirty || busy) return;
    if (!handlePattern.test(handle.trim())) {
      setError(t(handleRule));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const next = await op("actor.update", {
        handle: me.handle,
        ...(name.trim() !== me.name ? { name: name.trim() } : {}),
        ...(handle.trim() !== me.handle ? { newHandle: handle.trim() } : {}),
      });
      client.setQueryData(shellQueries.me.queryKey, (previous) =>
        previous ? { ...previous, ...next } : previous,
      );
      void client.invalidateQueries({ queryKey: opKey("actor.list") });
      playSound("success");
      toast(t("settings.saved"));
    } catch (failure) {
      playSound("error");
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const toggleSounds = (value: boolean, event?: Event) => {
    setPref("sounds", value);
    if (value) {
      if (event) unlockSoundFromGesture(event);
      playSound("toggle");
    }
  };

  return (
    <div className="flex flex-col gap-7 px-6 pt-5 pb-6">
      <form onSubmit={save} className="flex flex-col gap-4">
        <div className="flex flex-col gap-1.5">
          <label htmlFor={nameId} className="text-meta font-medium text-text-2">
            {t("settings.name")}
          </label>
          <Input
            id={nameId}
            value={name}
            maxLength={fieldLimits.displayName}
            autoComplete="name"
            onChange={(event) => {
              setName(event.target.value);
              setError(null);
            }}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor={handleId}
            className="text-meta font-medium text-text-2"
          >
            {t("settings.handle")}
          </label>
          <div className="relative">
            <span className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-body text-text-3">
              @
            </span>
            <Input
              id={handleId}
              value={handle}
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              aria-invalid={error ? true : undefined}
              aria-describedby={error ? errorId : undefined}
              onChange={(event) =>
                setHandle(event.target.value.toLowerCase().replace(/\s/g, ""))
              }
              className="pl-7 font-mono text-[14px]"
            />
          </div>
          <p className="text-[12px] text-text-3">{t("settings.handleHint")}</p>
          <FieldMessage id={errorId}>{error}</FieldMessage>
        </div>
        <div className="flex justify-end">
          <Button type="submit" variant="primary" disabled={!dirty || busy}>
            {busy ? t("settings.saving") : t("settings.save")}
          </Button>
        </div>
      </form>

      <LanguageSettings />

      <section aria-labelledby="device" className="flex flex-col gap-3">
        <h3 id="device" className="text-eyebrow font-semibold text-text-3">
          {t("settings.thisDevice")}
        </h3>
        <div className="flex flex-col gap-1.5">
          <span className="text-meta font-medium text-text-2">
            {t("settings.look")}
          </span>
          <Choice
            disabled={false}
            label={t("settings.look")}
            value={look}
            onChange={(value) => setLook(value)}
            options={looks.map((value) => ({
              value,
              label: t(lookLabels[value]),
            }))}
          />
          <p className="text-[12px] text-text-3">{t("settings.lookHint")}</p>
        </div>
        <Toggle
          label={t("sounds.interface")}
          hint={t("sounds.interfaceHint")}
          checked={prefs.sounds}
          masterSound
          onChange={toggleSounds}
        />
      </section>

      <PushSettings />

      {me.role === "owner" && (
        <section aria-labelledby="workspace" className="flex flex-col gap-1">
          <h3
            id="workspace"
            className="pb-1 text-eyebrow font-semibold text-text-3"
          >
            {t("settings.workspace")}
          </h3>
          <Link
            to="/meetings"
            onClick={close}
            className="flex min-h-12 items-center justify-between gap-4 rounded-control text-body"
          >
            <span>
              <span className="block font-medium text-text">
                {t("settings.meetings")}
              </span>
              <span className="block text-meta text-text-2">
                {t("settings.meetingsHint")}
              </span>
            </span>
            <IconChevron className="shrink-0 text-text-2" />
          </Link>
        </section>
      )}

      <div className="flex items-center justify-between border-t border-line pt-4">
        <span className="min-w-0 truncate text-meta text-text-3">
          {t("settings.signedInAs", { handle: me.handle })}
        </span>
        <Button
          variant="ghost"
          icon={<IconLogout />}
          onClick={async () => {
            close();
            await signOut();
          }}
        >
          {t("settings.signOut")}
        </Button>
      </div>
      <VersionLine />
    </div>
  );
}

function LanguageSettings() {
  const t = useT();
  const me = useMe();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const choose = async (
    value: "en" | "de" | "auto" | null,
    workspace: boolean,
  ) => {
    setError(null);
    setBusy(true);
    try {
      await op("language.set", { language: value, workspace });
      // A new document: the server resolves the language from the session and
      // the browser's whole preference list, the same way it does for every
      // other page, and the whole app is worded again.
      clearLanguageOverride();
      window.location.reload();
    } catch (failure) {
      playSound("error");
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-labelledby="language" className="flex flex-col gap-3">
      <div>
        <h3
          id="language"
          className="pb-1 text-eyebrow font-semibold text-text-3"
        >
          {t("settings.language")}
        </h3>
        <p className="text-meta text-text-2">{t("settings.languageHint")}</p>
      </div>
      <Choice
        disabled={busy}
        label={t("settings.language")}
        value={me.language}
        onChange={(value) => void choose(value as "en" | "de" | null, false)}
        options={[
          ...languages.map((code) => ({
            value: code,
            label: languageNames[code],
            lang: code,
          })),
          { value: null, label: t("settings.languageFollow") },
        ]}
      />
      {me.role === "owner" && (
        <div className="flex flex-col gap-1.5">
          <span className="text-meta font-medium text-text-2">
            {t("settings.workspaceLanguage")}
          </span>
          <Choice
            disabled={busy}
            label={t("settings.workspaceLanguage")}
            value={me.workspaceLanguage}
            onChange={(value) => void choose(value ?? "en", true)}
            options={[
              ...languages.map((code) => ({
                value: code,
                label: languageNames[code],
                lang: code,
              })),
              { value: "auto", label: t("settings.languageAuto") },
            ]}
          />
          <p className="text-[12px] text-text-3">
            {t("settings.workspaceLanguageHint")}
          </p>
        </div>
      )}
      <FieldMessage id="language-error">{error}</FieldMessage>
    </section>
  );
}

/** A few labelled choices in one row; the chosen one is lit. */
function Choice<V extends string | null>({
  label,
  value,
  options,
  disabled,
  onChange,
}: {
  label: string;
  value: V;
  options: { value: V; label: string; lang?: string }[];
  disabled: boolean;
  onChange: (value: V) => void;
}) {
  return (
    <fieldset
      aria-label={label}
      className="m-0 flex min-w-0 flex-wrap gap-1.5 border-0 p-0"
    >
      {options.map((option) => (
        <button
          key={option.value ?? "none"}
          type="button"
          lang={option.lang}
          disabled={disabled || option.value === value}
          aria-pressed={option.value === value}
          onClick={() => onChange(option.value)}
          className={cx(
            "press h-[30px] rounded-full px-3 text-meta font-medium outline-none transition-[background-color,color] duration-150 ease-out focus-visible:outline-solid pointer-coarse:h-11",
            option.value === value
              ? "glass-lit text-text"
              : "text-text-2 hover-fine:bg-fill-2 hover-fine:text-text",
          )}
        >
          {option.label}
        </button>
      ))}
    </fieldset>
  );
}
