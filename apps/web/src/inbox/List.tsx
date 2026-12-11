import { motion, useMotionValue, useTransform } from "motion/react";
import { useEffect, useRef } from "react";
import { useLanguage, useT } from "../i18n";
import { useActors, useMe } from "../shell/data";
import { timeAgo } from "../tasks/model";
import { Avatar } from "../ui/Avatar";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";
import { Kbd } from "../ui/Kbd";
import type { Card } from "./contract";
import type { StampLabel } from "./StackCard";
import {
  COMMIT_X,
  type Swipe,
  useInboxSwipe,
  type Velocity,
} from "./useInboxSwipe";

/**
 * The same cards as the stack, one line each, in the same order: for seeing
 * everything at once. Nothing here knows a kind; a row is what a card says
 * about itself. The selected row answers to the arrow keys like the top card.
 */
export function List({
  cards,
  selected,
  onOpen,
  onSwipe,
  armed,
  canSwipe,
  labelOf,
}: {
  cards: Card[];
  /** The key of the selected card. */
  selected: string | undefined;
  onOpen: (key: string) => void;
  onSwipe: (card: Card, dir: Swipe, velocity: Velocity) => boolean;
  armed: { key: string; label: string } | null;
  canSwipe: (card: Card) => boolean;
  labelOf: (card: Card, dir: Swipe) => StampLabel | null;
}) {
  const t = useT();
  const refs = useRef(new Map<string, HTMLLIElement>());
  useEffect(() => {
    if (selected)
      refs.current.get(selected)?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  return (
    <ul
      aria-label={t("webInbox.cards")}
      className="flex w-full flex-col gap-1.5"
    >
      {cards.map((card) => (
        <Row
          key={card.key}
          card={card}
          selected={card.key === selected}
          liRef={(element) => {
            if (element) refs.current.set(card.key, element);
            else refs.current.delete(card.key);
          }}
          onClick={() => onOpen(card.key)}
          onSwipe={(dir, velocity) => onSwipe(card, dir, velocity)}
          swipeable={canSwipe(card)}
          left={labelOf(card, "left")}
          right={labelOf(card, "right")}
          armed={
            armed?.key.startsWith(`${card.key}:`) ? armed.label : undefined
          }
        />
      ))}
    </ul>
  );
}

function Row({
  card,
  selected,
  liRef,
  onClick,
  onSwipe,
  swipeable,
  left,
  right,
  armed,
}: {
  card: Card;
  selected: boolean;
  liRef: (element: HTMLLIElement | null) => void;
  onClick: () => void;
  onSwipe: (dir: Swipe, velocity: Velocity) => boolean;
  swipeable: boolean;
  left: StampLabel | null;
  right: StampLabel | null;
  armed?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const actors = useActors();
  const me = useMe();
  const sender = card.from ? actors.byHandle.get(card.from.handle) : undefined;
  const x = useMotionValue(0);
  const showRight = useTransform(x, [24, COMMIT_X], [0, 1]);
  const showLeft = useTransform(x, [-24, -COMMIT_X], [0, 1]);
  const swipe = useInboxSwipe({
    x,
    enabled: (dir) => !!(dir === "right" ? right : left),
    onSwipe,
  });
  return (
    <li ref={liRef} aria-current={selected || undefined} className="relative">
      {swipeable && right && (
        <motion.span
          aria-hidden="true"
          style={{ opacity: showRight }}
          className="pointer-events-none absolute inset-y-0 left-0 flex items-center pl-2 text-meta font-medium text-minze"
        >
          {right.label}
        </motion.span>
      )}
      {swipeable && left && (
        <motion.span
          aria-hidden="true"
          style={{ opacity: showLeft }}
          className={cx(
            "pointer-events-none absolute inset-y-0 right-0 flex items-center pr-2 text-meta font-medium",
            left.tone === "danger" ? "text-glut" : "text-text-2",
          )}
        >
          {left.label}
        </motion.span>
      )}
      <motion.button
        style={{ x }}
        {...(swipeable && swipe)}
        onPointerDown={(event) => {
          if (swipeable && event.pointerType === "touch")
            swipe.onPointerDown(event);
        }}
        type="button"
        onClick={onClick}
        className={cx(
          "press flex min-h-14 w-full items-center gap-3 rounded-card px-3.5 py-2 text-left outline-none focus-visible:outline-2 focus-visible:outline-strom",
          selected ? "glass-lit" : "hover-fine:bg-fill-1",
          swipeable &&
            "relative touch-pan-y touch-pinch-zoom pointer-fine:select-text",
        )}
      >
        <span className="grid size-[30px] shrink-0 place-items-center">
          {sender ? (
            <Avatar actor={sender} size="md" me={sender.handle === me.handle} />
          ) : (
            <span className="size-2 rounded-full bg-text-3" />
          )}
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-body font-medium text-text">
            {card.title}
          </span>
          <span className="block truncate text-meta text-text-2">
            {card.from?.handle && (
              <>
                {card.from.handle}
                {card.from.viaAgent &&
                  ` ${t("taskHandover.viaAgent", { agent: card.from.viaAgent })}`}
                {" · "}
              </>
            )}
            {timeAgo(card.at, undefined, language)}
          </span>
          {armed && (
            <span
              role="status"
              className="block truncate text-meta text-text-2"
            >
              {armed} · {t("webInbox.again")}
            </span>
          )}
        </span>
        {selected && (right || left) && (
          <span className="hidden shrink-0 items-center gap-3 text-meta text-text-2 sm:flex">
            {left && !left.skip && (
              <span className="flex items-center gap-1.5">
                <Kbd keys={["←"]} />
                {left.label.replace(" …", "")}
              </span>
            )}
            {right && (
              <span className="flex items-center gap-1.5">
                <Kbd keys={["→"]} />
                {right.label.replace(" …", "")}
              </span>
            )}
          </span>
        )}
        <Chip
          tone={
            card.chip === "draft"
              ? "draft"
              : card.chip === "gold"
                ? "gold"
                : "default"
          }
          className="max-sm:hidden"
        >
          {card.eyebrow}
        </Chip>
      </motion.button>
    </li>
  );
}
