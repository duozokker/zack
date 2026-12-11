import { useQuery } from "@tanstack/react-query";
import { useDeferredValue, useId, useState } from "react";
import { useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useProjects } from "../shell/data";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";

export type Choice = { project?: string; task?: number; label: string };
export function TaskChoice({
  value,
  onChange,
  autoFocus = false,
  onEnterChoice,
  project,
  label,
}: {
  value?: Choice;
  onChange: (choice?: Choice) => void;
  autoFocus?: boolean;
  onEnterChoice?: (choice: Choice) => void;
  project?: string;
  label?: string;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [focused, setFocused] = useState(false);
  const projects = useProjects();
  const deferred = useDeferredValue(query.trim());
  const id = useId();
  const byProject = deferred.startsWith("#");
  const rows = useQuery({
    ...opQuery("search", { query: deferred, limit: 6 }),
    enabled: !!deferred && !byProject,
  }).data;
  const choices: Choice[] = byProject
    ? projects.list
        .filter(
          (item) =>
            (!project || item.slug === project) &&
            `${item.name} ${item.slug}`
              .toLowerCase()
              .includes(deferred.slice(1).toLowerCase()),
        )
        .slice(0, 6)
        .map((item) => ({ project: item.slug, label: item.name }))
    : (rows?.tasks ?? [])
        .filter((item) => !project || item.project === project)
        .map((item) => ({
          task: item.num,
          project: item.project ?? undefined,
          label: item.title,
        }));
  const shown = focused && !value && choices.length > 0;
  const pick = (choice: Choice) => {
    onChange(choice);
    setQuery("");
    setIndex(0);
  };
  if (value)
    return (
      <div className="well flex min-h-11 items-center gap-2 rounded-card px-3 text-body">
        {value.project && <Bead hue={projects.hue(value.project)} />}
        {value.task && (
          <span className="font-mono text-meta text-text-3">
            Z-{value.task}
          </span>
        )}
        <span className="flex-1 truncate">{value.label}</span>
        <Button
          size="sm"
          variant="ghost"
          type="button"
          aria-label={t("webTime.auswahlEntfernen")}
          onClick={() => onChange(undefined)}
        >
          {t("webTime.aendern")}
        </Button>
      </div>
    );
  return (
    <div className="relative">
      <Input
        value={query}
        aria-label={label ?? t("webTime.aufgabeOderProjekt")}
        placeholder={label ?? t("webTime.aufgabeOderProjekt")}
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={shown}
        aria-controls={shown ? id : undefined}
        aria-activedescendant={
          shown ? `${id}-${Math.min(index, choices.length - 1)}` : undefined
        }
        autoFocus={autoFocus}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onChange={(event) => {
          setQuery(event.target.value);
          setIndex(0);
        }}
        onKeyDown={(event) => {
          if (!shown) return;
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setIndex(
              (previous) =>
                (previous +
                  (event.key === "ArrowDown" ? 1 : choices.length - 1)) %
                choices.length,
            );
          }
          if (event.key === "Enter") {
            event.preventDefault();
            const selected = choices[Math.min(index, choices.length - 1)];
            if (onEnterChoice) onEnterChoice(selected);
            else pick(selected);
          }
          if (event.key === "Escape") {
            event.stopPropagation();
            setFocused(false);
          }
        }}
      />
      {shown && (
        <div
          role="listbox"
          aria-label={t("webTime.vorschlaege")}
          id={id}
          className="glass-sheet rim absolute z-10 mt-1 w-full rounded-card p-1.5"
        >
          {choices.map((choice, i) => (
            <button
              key={choice.task ?? choice.project}
              id={`${id}-${i}`}
              type="button"
              role="option"
              aria-selected={i === index}
              tabIndex={-1}
              className={`flex min-h-10 w-full items-center gap-2 rounded-control px-2.5 text-left text-meta ${i === index ? "glass-lit" : "hover-fine:bg-fill-2"}`}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => pick(choice)}
            >
              {choice.task ? (
                <span className="font-mono text-text-3">Z-{choice.task}</span>
              ) : (
                <Bead
                  hue={
                    choice.project ? projects.hue(choice.project) : undefined
                  }
                />
              )}
              <span className="truncate">{choice.label}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
