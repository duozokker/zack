import { createServerFn } from "@tanstack/react-start";
import { type Language, t } from "@zack/i18n";
import { useSyncExternalStore } from "react";
import { desktopRelease } from "../server/desktop-downloads.server";

export const getDesktopRelease = createServerFn({ method: "GET" }).handler(() =>
  desktopRelease(),
);

type Platform = "macos-universal" | "windows-x64" | "linux-x64";

function browserPlatform(): Platform | null {
  const agent = navigator.userAgent;
  if (/Android|iPhone|iPad|iPod/i.test(agent)) return null;
  if (/Macintosh/i.test(agent) && navigator.maxTouchPoints < 2)
    return "macos-universal";
  if (/Windows/i.test(agent) && !/ARM/i.test(agent)) return "windows-x64";
  if (/Linux.*x86_64/i.test(agent)) return "linux-x64";
  return null;
}

function noPlatform() {
  return null;
}

function subscribePlatform() {
  return () => {};
}

export function useDesktopPlatform() {
  return useSyncExternalStore(subscribePlatform, browserPlatform, noPlatform);
}

export function desktopDownloadLabel(
  version: string | undefined,
  language: Language,
) {
  const label = t(language, "login.desktopApp");
  return version ? `${label} · ${version}` : label;
}
