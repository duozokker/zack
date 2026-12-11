import type { CSSProperties } from "react";
import { useT } from "../i18n";
import { cx } from "./cx";
import { IconSpark } from "./icons";

export type AvatarActor = {
  handle: string;
  name: string;
  kind: "human" | "agent";
  color?: string | null;
};

const sizes = {
  xs: "size-5 text-[10px]",
  sm: "size-[26px] text-[11px]",
  md: "size-[30px] text-[12px]",
  lg: "size-[38px] text-[14px]",
} as const;

/** A stable hue per handle, used when the actor has no color. */
function tint(handle: string) {
  let hash = 2166136261;
  for (const char of handle)
    hash = Math.imul(hash ^ char.charCodeAt(0), 16777619) >>> 0;
  return `hsl(${hash % 360} 42% 40%)`;
}

/**
 * Humans are glass pearls in their colour with an initial. Agents are never a
 * circle and always carry the Schimmer. The current user gets a silver ring.
 */
export function Avatar({
  actor,
  size = "sm",
  me = false,
  className,
}: {
  actor: AvatarActor;
  size?: keyof typeof sizes;
  me?: boolean;
  /** Kept for callers; the ring no longer animates. */
  animateRing?: boolean;
  className?: string;
}) {
  const t = useT();
  const agent = actor.kind === "agent";
  const label = agent ? t("webUi.agentName", { name: actor.name }) : actor.name;
  return (
    <span
      role="img"
      aria-label={label}
      title={agent ? t("webUi.agentTitle", { name: actor.name }) : actor.name}
      className={cx(
        "relative inline-flex shrink-0 items-center justify-center font-semibold tracking-[0.02em] select-none",
        sizes[size],
        agent
          ? "schimmer-ring rounded-[32%] bg-deep text-contrast"
          : "rounded-full text-white bg-[radial-gradient(circle_at_30%_22%,color-mix(in_oklab,var(--c)_70%,#fff),var(--c)_55%,color-mix(in_oklab,var(--c)_70%,#000))]",
        !agent &&
          (me
            ? "shadow-[inset_0_1px_0_rgb(255_255_255/0.35),0_0_0_1.5px_var(--color-bg),0_0_0_3px_var(--color-silber)]"
            : "shadow-[inset_0_1px_0_rgb(255_255_255/0.35),0_0_0_1px_rgb(0_0_10/0.3)]"),
        className,
      )}
      style={
        agent
          ? undefined
          : ({ "--c": actor.color ?? tint(actor.handle) } as CSSProperties)
      }
    >
      {agent ? (
        <IconSpark className="relative size-[52%]" />
      ) : (
        <span
          aria-hidden="true"
          className="relative leading-none [text-shadow:0_1px_1px_rgb(0_0_10/0.35)]"
        >
          {(actor.name || actor.handle).charAt(0).toUpperCase()}
        </span>
      )}
    </span>
  );
}

/** Actor name; agents are set in mono with the spark glyph. */
export function ActorName({
  actor,
  className,
}: {
  actor: Pick<AvatarActor, "name" | "kind" | "handle">;
  className?: string;
}) {
  return (
    <span className={cx("inline-flex items-center gap-1", className)}>
      {actor.kind === "agent" && (
        <IconSpark size={11} className="shrink-0 text-[#b9a8ff]" />
      )}
      <span
        className={
          actor.kind === "agent" ? "font-mono text-[0.9em]" : undefined
        }
      >
        {actor.kind === "agent" ? actor.handle : actor.name}
      </span>
    </span>
  );
}
