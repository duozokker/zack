import { useState } from "react";
import { useT } from "../i18n";
import type { Card } from "./contract";

/** Changing checkboxes edits the card; only the ordinary confirm action sends it. */
export function useSelection() {
  const t = useT();
  const [picked, setPicked] = useState<Record<string, string[]>>({});
  return (
    key: string,
    choices: string[],
    recommended: string | null,
    send: (values: string[]) => Promise<unknown>,
  ): Pick<Card, "selection" | "options"> => {
    const values = (picked[key] ?? (recommended ? [recommended] : [])).filter(
      (value) => choices.includes(value),
    );
    return {
      selection: {
        choices,
        values,
        recommended,
        toggle: (choice) =>
          setPicked((current) => {
            const previous = current[key] ?? values;
            return {
              ...current,
              [key]: previous.includes(choice)
                ? previous.filter((value) => value !== choice)
                : [...previous, choice],
            };
          }),
      },
      options: values.length
        ? [
            {
              label: t("webInbox.confirmSelection"),
              tone: "primary",
              swipe: "right",
              run: () => send(values),
            },
          ]
        : [],
    };
  };
}
