import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { copyTick, playSound } from "../settings/sound";
import { toast } from "../ui/Toast";

/** Copies text; `copied` is true for a moment afterwards. */
export function useCopy() {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      playSound("error");
      toast.error(t("webAgents.copyManually"));
      return false;
    }
    copyTick();
    setCopied(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setCopied(false), 1600);
    return true;
  };
  return { copied, copy };
}
