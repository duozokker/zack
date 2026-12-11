import type { ReactNode } from "react";
import { cx } from "../ui/cx";

export function Toggle({
  label,
  hint,
  checked,
  detail,
  disabled,
  busy,
  masterSound,
  onChange,
  after,
}: {
  label: string;
  hint: string;
  checked: boolean;
  detail?: string;
  /** Shown under the row, outside the label (a link to what was switched on). */
  after?: ReactNode;
  disabled?: boolean;
  busy?: boolean;
  /** Marks the master sound switch so turning sound off stays silent. */
  masterSound?: boolean;
  onChange: (value: boolean, event?: Event) => void;
}) {
  const row = (
    <label className="flex min-h-12 cursor-default items-center gap-4 rounded-control py-1.5">
      <span className="min-w-0 flex-1">
        <span className="block text-body font-medium text-text">{label}</span>
        <span className="block text-meta leading-[18px] text-text-2">
          {hint}
        </span>
        {detail && (
          <span className="mt-1 block text-[13px] leading-[17px] text-text-3">
            {detail}
          </span>
        )}
      </span>
      <input
        type="checkbox"
        role="switch"
        aria-label={label}
        aria-checked={checked}
        checked={checked}
        disabled={disabled}
        aria-disabled={busy || disabled}
        data-sound="toggle"
        data-sound-master={masterSound ? "" : undefined}
        onChange={(event) => {
          if (!busy) onChange(event.target.checked, event.nativeEvent);
        }}
        className="peer sr-only"
      />
      <span
        aria-hidden="true"
        className={cx(
          "relative h-[26px] w-[44px] shrink-0 rounded-full transition-[background-color,box-shadow] duration-200 ease-[var(--ease-out)] peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-strom",
          checked
            ? "bg-strom shadow-[inset_0_1px_0_rgb(255_255_255/0.3),0_0_14px_rgb(111_157_255/0.45)]"
            : "bg-fill-2 shadow-[inset_0_0_0_1px_var(--color-line-strong)]",
        )}
      >
        <span
          className={cx(
            "absolute top-[3px] left-[3px] size-5 rounded-full shadow-[0_1px_3px_rgb(0_0_12/0.5)] transition-[translate,background-color] duration-200 ease-[var(--ease-out)]",
            checked ? "translate-x-[18px] bg-white" : "bg-text-2",
          )}
        />
      </span>
    </label>
  );
  return after ? (
    <div>
      {row}
      {after}
    </div>
  ) : (
    row
  );
}
