import { useState } from "react";
import { useT } from "../i18n";
import { Button } from "./Button";

export function MultipleChoice({
  options,
  initial,
  disabled,
  onSave,
}: {
  options: string[];
  initial?: string[] | null;
  disabled?: boolean;
  onSave: (values: string[]) => void;
}) {
  const t = useT();
  const [values, setValues] = useState(initial ?? []);
  return (
    <fieldset disabled={disabled} className="grid gap-1">
      <legend className="text-meta text-text-2">
        {t("webUi.multipleAnswers")}
      </legend>
      {options.map((option) => (
        <label key={option} className="flex min-h-11 items-center gap-2">
          <input
            type="checkbox"
            checked={values.includes(option)}
            onChange={(event) =>
              setValues(
                event.target.checked
                  ? [...values, option]
                  : values.filter((value) => value !== option),
              )
            }
          />
          {option}
        </label>
      ))}
      <Button
        className="justify-self-start"
        disabled={!values.length || disabled}
        onClick={() => onSave(values)}
      >
        {t("webUi.confirmSelection")}
      </Button>
    </fieldset>
  );
}
