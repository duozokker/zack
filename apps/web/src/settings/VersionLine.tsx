import { useT } from "../i18n";
import { buildLabel } from "../lib/build-info";
import { toast } from "../ui/Toast";
import { copyTick, playSound } from "./sound";

/** Copy "Zack 0.5.0 · abc1234", the text to quote when reporting a problem. */
export async function copyVersion(t: ReturnType<typeof useT>) {
  try {
    await navigator.clipboard.writeText(`Zack ${buildLabel}`);
    copyTick();
    toast(t("settings.versionCopied"));
  } catch {
    playSound("error");
    toast(t("settings.versionCopyFailed"));
  }
}

/** A quiet line with the version of this build; a click copies it. */
export function VersionLine() {
  const t = useT();
  return (
    <button
      type="button"
      onClick={() => void copyVersion(t)}
      title={t("settings.versionCopy")}
      className="-mt-3 self-center rounded-control px-2 py-1 font-mono text-[12px] text-text-3 outline-none transition-colors duration-150 hover-fine:text-text-2 focus-visible:outline-solid"
    >
      Zack {buildLabel}
    </button>
  );
}
