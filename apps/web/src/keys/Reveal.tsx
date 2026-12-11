import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { errorText, op } from "../lib/api";
import { copyTick, playSound } from "../settings/sound";
import { Button } from "../ui/Button";
import { IconCheck, IconCopy } from "../ui/icons";
import { toast } from "../ui/Toast";

/** How long a shown value stays on screen. */
const SHOWN_MS = 30_000;

/**
 * One value, masked until asked for. "Anzeigen" fetches it once (recorded on
 * the server) and hides it again after 30 seconds, when the tab is left or
 * when this unmounts; "Kopieren" fetches it straight to the clipboard without
 * showing it. The value lives only in this component's state: never in the
 * query cache, the URL or a toast.
 */
export function Reveal({ name, bundle }: { name: string; bundle: string }) {
  const t = useT();
  const [value, setValue] = useState<string | null>(null);
  const [busy, setBusy] = useState<"reveal" | "copy" | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (value === null) return;
    const timer = setTimeout(() => setValue(null), SHOWN_MS);
    const hide = () => {
      if (document.visibilityState === "hidden") setValue(null);
    };
    document.addEventListener("visibilitychange", hide);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", hide);
    };
  }, [value]);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);

  const fetchValue = async (intent: "reveal" | "copy") => {
    setBusy(intent);
    try {
      const reply = await op("key.reveal", { name, bundle, intent });
      return "value" in reply && typeof reply.value === "string"
        ? reply.value
        : null;
    } catch (error) {
      playSound("error");
      toast.error(errorText(error));
      return null;
    } finally {
      setBusy(null);
    }
  };
  const copy = async () => {
    const text = value ?? (await fetchValue("copy"));
    if (text === null) return;
    try {
      await navigator.clipboard.writeText(text);
      copyTick();
      setCopied(true);
      toast(t("webKeys.keyCopied", { name }));
    } catch {
      playSound("error");
      toast.error(t("webKeys.kopierenGingNichtZeig"));
    }
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2 max-sm:flex-wrap">
        <output
          aria-live="polite"
          aria-label={
            value === null
              ? t("webKeys.verdeckt", { name })
              : t("webKeys.wertVon", { name })
          }
          className="well flex min-h-11 min-w-0 flex-1 items-center overflow-x-auto rounded-[12px] px-3.5 py-2 font-mono text-[13px] whitespace-nowrap text-text select-all max-sm:basis-full"
        >
          {value === null ? (
            <span aria-hidden="true" className="tracking-[0.2em] text-text-3">
              ••••••••••••••••
            </span>
          ) : (
            value
          )}
        </output>
        <Button
          disabled={busy !== null}
          onClick={async () =>
            value === null
              ? setValue(await fetchValue("reveal"))
              : setValue(null)
          }
        >
          {value === null ? t("webKeys.anzeigen") : t("webKeys.verbergen")}
        </Button>
        <Button
          disabled={busy !== null}
          icon={copied ? <IconCheck /> : <IconCopy />}
          onClick={() => void copy()}
        >
          {copied ? t("webKeys.kopiert") : t("webKeys.kopieren")}
        </Button>
      </div>
      <p className="text-meta text-text-3">
        {value === null
          ? t("webKeys.anzeigenUndKopierenWerden")
          : t("webKeys.verschwindetNach30Sekunden")}
      </p>
    </div>
  );
}
