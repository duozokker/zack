import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../i18n";
import { pass, useShortcut } from "../keyboard/registry";
import { opKey, opQuery } from "../lib/api";
import { usePushDevices } from "../settings/push-device";
import { openSettings } from "../settings/Settings";
import { playSound } from "../settings/sound";
import { shellQueries, useMe } from "../shell/data";
import { useTaskActions } from "../tasks/actions";
import { PickerCommand } from "../tasks/pickers";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { EmptyState } from "../ui/EmptyState";
import { Kbd } from "../ui/Kbd";
import { useReducedMotion } from "../ui/metal-budget";
import { StateRing } from "../ui/StateRing";
import { toast, undoVisibleToast } from "../ui/Toast";
import { CardFrame } from "./CardFrame";
import type { Card, CardEnv, CardOption, CardReply } from "./contract";
import { List } from "./List";
import type { InboxItem } from "./model";
import { keepOf, Noted } from "./Noted";
import { pile, rearrange, type Session, waitingBehind } from "./order";
import { useAllCards, usePileCount } from "./registry";
import { useInboxCache } from "./resolve";
import { type Leave, StackCard, type StampLabel } from "./StackCard";
import type { Swipe, Velocity } from "./useInboxSwipe";

/** Cards drawn: the top one and two hinted behind it. */
const VISIBLE = 3;
/** How fast a card leaves when a key, not a hand, sends it (px/s). */
const KEY_SPEED = 1800;

type Step = {
  card: Card;
  undoable: boolean;
  /** Names exactly the writes this decision made, so Z undoes those and no others. */
  tag: object;
  /** Settles when the write has: true if it went through. */
  settled: Promise<boolean>;
  /** Only some rows of a card that stays: undo does not move the card. */
  part?: boolean;
};
type View = "stack" | "list";
type Armed = { key: string; label: string };

const viewKey = (id: string) => `zack:inbox-view:${id}`;
function readView(id: string): View {
  try {
    return localStorage.getItem(viewKey(id)) === "list" ? "list" : "stack";
  } catch {
    return "stack";
  }
}

/**
 * The Inbox: a pile of cards, one on top. Right takes the affirmative or
 * recommended option, left the negative or "not now" one; the same by finger
 * (the card follows it, a label fades in on the side it is pulled to), by the
 * arrow keys and, for the exact option, by 1 to 4. ↓ moves on (the card goes
 * to the back), ↑ goes back, Z undoes, R answers in your own words, Enter
 * opens the details. A decision takes effect at once; the card that leaves
 * is drawn on its own, so the next key already acts on the next card. The
 * list view shows the same cards, one line each.
 */
export function Stack({
  items,
  focus,
}: {
  items: InboxItem[];
  focus?: string;
}) {
  const t = useT();
  const reduced = useReducedMotion();
  const actions = useTaskActions();
  const cache = useInboxCache();
  const me = useMe();
  const client = useQueryClient();

  const [view, setViewState] = useState<View>("stack");
  // biome-ignore lint/correctness/useExhaustiveDependencies: the view is read once per person
  useEffect(() => {
    const next = readView(me.id);
    setViewState(next);
    // In the list, the card a link opened is open, not one line among many.
    if (next === "list" && focus) setOpened(`request:${focus}`);
  }, [me.id]);
  const setView = (next: View) => {
    setViewState(next);
    setOpened(null);
    try {
      localStorage.setItem(viewKey(me.id), next);
    } catch {
      // The choice only lasts for this visit.
    }
  };

  const [picker, setPicker] = useState<{
    current?: string | null;
    done: (value: string | null | undefined) => void;
  } | null>(null);
  const pickAssignee = useCallback(
    (current?: string | null) =>
      new Promise<string | null | undefined>((done) =>
        setPicker({ current, done }),
      ),
    [],
  );
  const env: CardEnv = useMemo(
    () => ({ focus, pickAssignee }),
    [focus, pickAssignee],
  );

  const everything = useAllCards(items, env);
  // Blockers are the pile; records and notes sit under it and never block.
  // A card whose write is still in flight stays hidden, whatever a refetch says.
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const pendingRef = useRef(pending);
  const setPendingKey = (key: string, on: boolean) => {
    const next = new Set(pendingRef.current);
    if (on) next.add(key);
    else next.delete(key);
    pendingRef.current = next;
    setPending(next);
  };
  const noted = everything.filter(
    (card) => card.group === "noted" && !pending.has(card.key),
  );
  // List view: which row is selected, and whether its card is open.
  const [selectedKey, setSelectedKey] = useState<string | undefined>();
  const [opened, setOpened] = useState<string | null>(null);
  // The order of this Inbox session, set by the first cards shown and kept
  // after every refetch: cards that leave drop out, new ones join the end.
  const [session, setSession] = useState<Session | null>(null);
  // A request link (`?r=`) brings its card to the top once, also a later one,
  // and the card open or selected follows it.
  const link = focus ? `request:${focus}` : undefined;
  const [linked, setLinked] = useState(link);
  const [promote, setPromote] = useState(link);
  // Detail is per card: a new top card starts closed, except the card a link
  // opened, which starts expanded.
  const [detail, setDetail] = useState<string | null>(link ?? null);
  if (link !== linked) {
    setLinked(link);
    setPromote(link);
    if (link) {
      setSelectedKey(link);
      setDetail(link);
      if (opened || view === "list") setOpened(link);
    } else if (linked && opened === linked) setOpened(null);
  }
  // Cards in flight keep their place and arrival in the session, so a failed
  // write or an undo brings them back where they were.
  const placing = pile(
    session,
    everything.filter((card) => card.group !== "noted"),
    promote,
    pending,
  );
  if (placing.next) setSession(placing.next);
  if (placing.placed) setPromote(undefined);
  const queue = placing.queue.filter((card) => !pending.has(card.key));
  const queueRef = useRef(queue);
  queueRef.current = queue;
  /** Sets the order now: the next key press already sees it. */
  const keep = (next: Card[]) => {
    queueRef.current = next;
    arrange(next.map((card) => card.key));
  };
  /** The session's new order; cards in flight it does not name keep their slot. */
  const arrange = (keys: string[]) =>
    setSession((now) => ({
      keys: rearrange(now?.keys ?? [], keys, pendingRef.current),
      late: now?.late ?? [],
    }));
  /** Cards the person put back this sitting: the waiting line does not name them again. */
  const skipped = useRef(new Set<string>());

  const [leaving, setLeavingState] = useState<{ card: Card; leave: Leave }[]>(
    [],
  );
  /** The cards on their way out, known at once to the next key press. */
  const awayRef = useRef(new Set<string>());
  const setLeaving = (
    update: (
      entries: { card: Card; leave: Leave }[],
    ) => { card: Card; leave: Leave }[],
  ) =>
    setLeavingState((entries) => {
      const next = update(entries);
      awayRef.current = new Set(next.map((entry) => entry.card.key));
      return next;
    });
  const leave = (card: Card, dir: Swipe, velocity?: Velocity) => {
    const speed = velocity ?? {
      x: dir === "right" ? KEY_SPEED : -KEY_SPEED,
      y: 0,
    };
    awayRef.current = new Set(awayRef.current).add(card.key);
    setLeaving((l) => [
      ...l.filter((entry) => entry.card.key !== card.key),
      { card, leave: { dir, velocity: speed } },
    ]);
  };
  const history = useRef<Step[]>([]);

  const inList = view === "list" && !opened;
  const selectedCard =
    queue.find((card) => card.key === selectedKey) ?? queue[0];
  const openedCard = opened
    ? queue.find((card) => card.key === opened)
    : undefined;
  /** The card the person sees and acts on: never one that is leaving. */
  const current = () => {
    const live = queueRef.current.filter(
      (card) => !awayRef.current.has(card.key),
    );
    if (opened) return live.find((card) => card.key === opened);
    if (view === "stack") return live[0];
    return live.find((card) => card.key === selectedKey) ?? live[0];
  };

  const away = new Set(leaving.map((entry) => entry.card.key));
  // An open card whose write is in flight holds its place empty: the linked
  // request's settled card takes it, not the rest of the pile or "All done".
  const holding = !!opened && pending.has(opened);
  const shown = openedCard
    ? [openedCard]
    : holding
      ? []
      : queue.filter((card) => !away.has(card.key)).slice(0, VISIBLE);
  const head = shown[0];
  const active = view === "list" && !opened ? selectedCard : head;
  const readOnlyLink =
    !!active && active.key === linked && !active.items.length && !inList;
  // An agent waits on a card that arrived behind the pile: one quiet line
  // names it; nothing moves until the person asks (click or F).
  const behind = readOnlyLink
    ? undefined
    : waitingBehind(
        queue.filter((card) => !away.has(card.key)),
        session?.late ?? [],
        skipped.current,
        active?.key,
      );
  const forward = () => {
    if (!behind) return;
    keep([behind, ...queueRef.current.filter((c) => c.key !== behind.key)]);
    setSelectedKey(behind.key);
    setOpened(null);
  };

  const detailOpen = !!head && detail === head.key;
  const root = useRef<HTMLDivElement>(null);
  const replyEls = useRef(
    new Map<number, HTMLInputElement | HTMLButtonElement>(),
  );

  // Armed: an option that is hard to take back was swiped or keyed once.
  const [armed, setArmed] = useState<Armed | null>(null);
  const headKey = head?.key;
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new top card disarms
  useEffect(() => setArmed(null), [headKey, view]);
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(null), 6000);
    return () => clearTimeout(timer);
  }, [armed]);

  // Focus never gets lost: when the card that held it is gone, the stack takes it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: run when the top card changes
  useEffect(() => {
    const focused = document.activeElement;
    if (!focused || focused === document.body)
      root.current?.focus({ preventScroll: true });
  }, [headKey, view, opened]);

  const rollback = async (step: Step) => {
    history.current = history.current.filter((entry) => entry !== step);
    await actions.undoTag(step.tag);
    cache(step.card.items, "show");
  };

  const decide = (
    card: Card,
    option: Pick<CardOption, "undo" | "swipe" | "rows">,
    run: () => Promise<unknown>,
    velocity?: Velocity,
  ) => {
    // One decision per card until its write has settled.
    if (pendingRef.current.has(card.key)) return;
    if (option.rows?.length && option.rows.length < card.items.length)
      return decidePart(card, option.rows, option.undo, run);
    playSound("clear");
    if (option.swipe && !inList) leave(card, option.swipe, velocity);
    const rest = queueRef.current.filter((c) => c.key !== card.key);
    // If it ever comes back (undo, error), it comes back on top.
    arrange([card.key, ...rest.map((c) => c.key)]);
    queueRef.current = rest;
    const tag = {};
    setPendingKey(card.key, true);
    cache(card.items, "hide");
    setArmed(null);
    // The linked request stays open in the list, so its settled card
    // ("Already answered …") shows in place; any other card closes.
    const linkCard = card.key === link;
    if (!linkCard) setOpened(null);
    const write = actions.tagged(tag, run);
    const settled = write.then(
      () => true,
      () => false,
    );
    const step: Step = {
      card,
      undoable: option.undo !== "none",
      tag,
      settled,
    };
    history.current.push(step);
    void write
      .catch(async () => {
        await rollback(step);
        setLeaving((l) => l.filter((entry) => entry.card.key !== card.key));
        // A failed write brings the question back closed, as before.
        if (linkCard) setOpened((key) => (key === card.key ? null : key));
      })
      // The card stays out until the server's own list has been read again;
      // for the linked request (`?r=`) also the requests it is drawn from, so
      // an answer turns it straight into its settled card, not the old
      // question or a loading card. A read of them that started during the
      // write may still carry the open request, so it is dropped first.
      .finally(() =>
        Promise.all([
          client.invalidateQueries({ queryKey: shellQueries.inbox.queryKey }),
          linkCard && focus
            ? client
                .cancelQueries({ queryKey: opKey("request.list") })
                .then(() =>
                  Promise.all([
                    client.invalidateQueries({
                      queryKey: opKey("request.list"),
                    }),
                    client.query(opQuery("request.list", { id: focus })),
                  ]),
                )
            : undefined,
        ])
          .catch(() => undefined)
          .finally(() => setPendingKey(card.key, false)),
      );
  };

  /**
   * Some of a card's rows (a batch of drafts: take these, discard those): the
   * card stays with the rows left, only these are hidden, and Z takes back
   * exactly this write.
   */
  const decidePart = (
    card: Card,
    rows: InboxItem[],
    undo: CardOption["undo"],
    run: () => Promise<unknown>,
  ) => {
    const tag = {};
    playSound("clear");
    cache(rows, "hide");
    setArmed(null);
    const write = actions.tagged(tag, run);
    const settled = write.then(
      () => true,
      () => false,
    );
    const step: Step = {
      card: { ...card, items: rows },
      undoable: undo !== "none",
      tag,
      settled,
      part: true,
    };
    history.current.push(step);
    void write
      .catch(() => rollback(step))
      .finally(
        () =>
          void client.invalidateQueries({
            queryKey: shellQueries.inbox.queryKey,
          }),
      );
  };

  /** Chooses an option for a card; false when the card stays. */
  const choose = (card: Card, option: CardOption, velocity?: Velocity) => {
    if (option.disabled) return false;
    if (option.step) {
      void option.run();
      return false;
    }
    if (option.ask) {
      void option.ask().then((value) => {
        if (value !== undefined)
          decide(card, option, () => option.run(value), velocity);
      });
      return !!velocity && false;
    }
    decide(card, option, () => option.run(), velocity);
    return !(option.rows?.length && option.rows.length < card.items.length);
  };

  const skip = (dir: Swipe, velocity?: Velocity, card = current()) => {
    if (!card || queueRef.current.length < 2) return false;
    if (!inList) leave(card, dir, velocity);
    skipped.current.add(card.key);
    keep([...queueRef.current.filter((c) => c.key !== card.key), card]);
    return !inList;
  };

  const directionOf = (card: Card, dir: Swipe, canSkip: boolean) =>
    readOnlyLink
      ? undefined
      : (card.options.find((entry) => entry.swipe === dir && !entry.disabled) ??
        (canSkip && dir === "left" && queueRef.current.length > 1
          ? "skip"
          : undefined));

  /** A list swipe can answer a decision, including one with a follow-up step. */
  const canSwipeRow = (card: Card) =>
    card.rowSwipe !== false &&
    !card.question &&
    !card.selection &&
    card.options.some(
      (option) => option.swipe && !option.step && !option.disabled,
    );

  /** A swipe or an arrow key: right is yes, left is no or not now. */
  const direct = (dir: Swipe, velocity?: Velocity, target?: Card) => {
    const rowSwipe = inList && !!target;
    const card = rowSwipe
      ? queueRef.current.find((entry) => entry.key === target.key)
      : current();
    if (!card || (target && target.key !== card.key)) return false;
    if (rowSwipe && !canSwipeRow(card)) return false;
    const option = directionOf(card, dir, view === "stack" || rowSwipe);
    if (!option) return false;
    if (option === "skip") return skip(dir, velocity, card);
    if (option.arm && armed?.key !== `${card.key}:${option.label}`) {
      setArmed({ key: `${card.key}:${option.label}`, label: option.label });
      return false;
    }
    if (rowSwipe && option.step) {
      setSelectedKey(card.key);
      setOpened(card.key);
    }
    return choose(card, option, velocity);
  };

  const reply = (card: Card, entry: CardReply, value: string) =>
    decide(card, { undo: entry.undo }, () => entry.run(value));

  const goBack = () => {
    if (readOnlyLink) return;
    if (view === "list" && !opened) {
      const index = queueRef.current.findIndex(
        (c) => c.key === selectedCard?.key,
      );
      setSelectedKey(queueRef.current[Math.max(0, index - 1)]?.key);
      return;
    }
    const card = current();
    if (card?.back?.()) return;
    const live = queueRef.current.filter((c) => !awayRef.current.has(c.key));
    const last = live.at(-1);
    if (!last || live.length < 2 || opened) return;
    keep([last, ...queueRef.current.filter((c) => c.key !== last.key)]);
  };
  const goNext = () => {
    if (readOnlyLink) return;
    if (view === "list" && !opened) {
      const index = queueRef.current.findIndex(
        (c) => c.key === selectedCard?.key,
      );
      setSelectedKey(
        queueRef.current[Math.min(queueRef.current.length - 1, index + 1)]?.key,
      );
      return;
    }
    if (!opened) skip("left");
  };

  const undo = () => {
    if (readOnlyLink) return;
    const step = history.current.pop();
    if (!step) {
      // Nothing decided in this sitting: the newest visible offer wins, as
      // everywhere else, before the older task steps.
      if (!undoVisibleToast()) actions.undo();
      return;
    }
    if (!step.undoable) {
      toast(t("webInbox.noUndo"));
      history.current = [];
      return;
    }
    // Exactly this card's own write, waited for if it is still on its way;
    // the card comes back only once the server has taken it back.
    void step.settled.then(async (written) => {
      if (!written) return;
      if (!(await actions.undoTag(step.tag))) {
        toast(t("webInbox.noUndo"));
        return;
      }
      // Some rows of a card that stayed: the card keeps its place.
      if (!step.part)
        arrange([step.card.key, ...queueRef.current.map((c) => c.key)]);
      cache(step.card.items, "show");
    });
  };

  /** A row of the Notiert list: one click, optimistic, Z takes it back. */
  const takeNote = (card: Card, option: CardOption) =>
    decide(card, { undo: option.undo }, () => option.run());
  const keepAll = () => {
    // A harvest is reviewed first; "alle" never reaches it blind.
    for (const card of noted.filter((entry) => !entry.batch)) {
      const option = keepOf(card);
      if (option) takeNote(card, option);
    }
  };

  const toggleDetail = (card: Card) => {
    if (card.detail) setDetail((open) => (open === card.key ? null : card.key));
    else card.open?.();
  };

  useShortcut("inbox.option", (event) => {
    const card = current();
    if (!card || (view === "list" && !opened)) return;
    const option = card.options[Number(event.key) - 1];
    if (option) choose(card, option);
  });
  useShortcut(
    "inbox.decide",
    (event) => void direct(event.key === "ArrowRight" ? "right" : "left"),
  );
  useShortcut("inbox.move", (event) =>
    event.key === "ArrowDown" || event.key === "j" ? goNext() : goBack(),
  );
  useShortcut("undo", undo);
  useShortcut("inbox.card", (event) => {
    const card = current();
    if (event.key === "r") {
      if (card?.replies?.length) {
        const field = replyEls.current.get(0);
        if (field instanceof HTMLButtonElement) field.click();
        else field?.focus();
      }
      return;
    }
    if (event.key === "o") {
      card?.open?.();
      return;
    }
    // F only while the line names a card; otherwise the key stays free.
    if (event.key === "f") {
      if (!behind) return pass;
      forward();
      return;
    }
    // Enter, D: details; in the list, open the row.
    if (inList) {
      if (selectedCard) setOpened(selectedCard.key);
      return;
    }
    if (!card) return;
    // On a question Enter is the recommended answer, like → (D opens details).
    if (
      event.key === "Enter" &&
      card.question &&
      card.options.some((option) => option.swipe === "right")
    )
      void direct("right");
    else toggleDetail(card);
  });
  useShortcut(
    "close",
    () => {
      if (opened) setOpened(null);
      else setDetail(null);
    },
    { enabled: !!opened || detailOpen },
  );

  // Progress of this sitting: every card decided turns a block to chrome.
  const most = useRef(0);
  most.current = Math.max(most.current, queue.length);
  const decided = Math.max(0, most.current - queue.length);

  const push = usePushDevices(true);
  // The badge counts the pile from the rows, as the rail, push and Slack do.
  const count = usePileCount(items);
  useEffect(() => {
    if (
      !push.current ||
      !push.list.data?.publicKey ||
      typeof Notification === "undefined" ||
      Notification.permission !== "granted"
    )
      return;
    void navigator.setAppBadge?.(count).catch(() => undefined);
  }, [push.current, push.list.data?.publicKey, count]);
  const canSetUpPush =
    push.support === "supported" &&
    typeof Notification !== "undefined" &&
    Notification.permission === "default" &&
    !!push.list.data?.publicKey &&
    push.local.isSuccess &&
    !push.current;

  const notedList = (
    <Noted cards={noted} onChoose={takeNote} onKeepAll={keepAll} />
  );

  if (!head && !selectedCard && !leaving.length && !holding)
    return (
      <div data-inbox>
        <EmptyState
          className="min-h-[50vh]"
          hint={t("webInbox.emptyHint")}
          action={
            canSetUpPush ? (
              <button
                type="button"
                onClick={() => openSettings()}
                className="press min-h-11 rounded-control px-3 text-meta font-semibold text-strom outline-none focus-visible:outline-2 focus-visible:outline-strom"
              >
                {t("webInbox.setUpPush")}
              </button>
            ) : undefined
          }
        >
          <span className="mb-3 flex justify-center">
            <StateRing state="done" size={44} />
          </span>
          <span className="block text-[22px] leading-7 font-semibold text-text">
            {t("webInbox.allDone")}
          </span>
        </EmptyState>
        {notedList}
      </div>
    );

  const labelOf = (
    card: Card,
    dir: Swipe,
    canSkip: boolean,
  ): StampLabel | null => {
    const option = directionOf(card, dir, canSkip);
    if (!option) return null;
    if (option === "skip")
      return { label: t("webInbox.next"), tone: "plain", skip: true };
    return {
      label: option.arm ? `${option.label} …` : option.label,
      tone:
        option.tone === "danger"
          ? "danger"
          : dir === "right"
            ? "primary"
            : "plain",
    };
  };

  return (
    <div
      ref={root}
      data-inbox
      tabIndex={-1}
      className="flex w-full flex-col items-center outline-none"
    >
      <div className="mb-3 flex w-full items-center justify-between gap-3">
        <ViewSwitch view={view} onChange={setView} />
        <div
          className="day-blocks [--block:13px] max-md:hidden"
          aria-hidden="true"
        >
          {Array.from({ length: Math.min(most.current, 24) }, (_, index) => (
            <i
              // biome-ignore lint/suspicious/noArrayIndexKey: blocks have no identity, only an order
              key={index}
              data-state={index < decided ? "done" : undefined}
              style={{
                ["--bx" as string]: `${(index * 37 + 12) % 100}%`,
                ["--by" as string]: `${(index * 53 + 30) % 100}%`,
              }}
            />
          ))}
        </div>
      </div>

      {behind && (
        <button
          type="button"
          onClick={forward}
          className="press mb-3 flex min-h-11 w-full items-center gap-2.5 rounded-control px-3 text-left text-meta text-text-2 outline-none hover-fine:bg-fill-1 hover-fine:text-text focus-visible:outline-2 focus-visible:outline-strom"
        >
          <span
            aria-hidden="true"
            className="size-1.5 shrink-0 rounded-full bg-gold"
          />
          <span className="min-w-0 flex-1 truncate">
            {t("inboxWaiting.line", {
              who: behind.waiting ?? "",
              title: behind.title,
            })}
          </span>
          <span className="flex shrink-0 items-center gap-1.5 font-medium">
            <Kbd keys={["F"]} />
            {t("inboxWaiting.forward")}
          </span>
        </button>
      )}

      {inList ? (
        <List
          cards={queue}
          selected={selectedCard?.key}
          armed={armed}
          onSwipe={(card, dir, velocity) => direct(dir, velocity, card)}
          canSwipe={canSwipeRow}
          labelOf={(card, dir) => labelOf(card, dir, canSwipeRow(card))}
          onOpen={(key) => {
            setSelectedKey(key);
            setOpened(key);
          }}
        />
      ) : (
        // One size for every card, so nothing moves between kinds.
        <div className="relative h-[clamp(540px,calc(100dvh-300px),660px)] w-full">
          {[
            ...leaving.map((entry) => ({
              card: entry.card,
              depth: 0,
              leave: entry.leave as Leave | null,
            })),
            ...shown.map((card, depth) => ({
              card,
              depth,
              leave: null as Leave | null,
            })),
          ].map(({ card, depth, leave }) => (
            <StackCard
              key={card.key}
              depth={depth}
              leave={leave}
              interactive={!leave && depth === 0}
              draft={!!card.draft}
              labels={{
                right: labelOf(card, "right", view === "stack"),
                left: labelOf(card, "left", view === "stack"),
              }}
              reduced={reduced}
              settling={leaving.length > 0}
              onSwipe={(dir, velocity) => direct(dir, velocity, card)}
              onTap={() => toggleDetail(card)}
              onGone={() =>
                setLeaving((l) =>
                  l.filter((entry) => entry.card.key !== card.key),
                )
              }
            >
              <CardFrame
                card={card}
                active={!leave && depth === 0}
                detailOpen={depth === 0 && !leave && detailOpen}
                armed={
                  armed?.key.startsWith(`${card.key}:`)
                    ? armed.label
                    : undefined
                }
                onChoose={(option) => choose(card, option)}
                onReply={(entry, value) => reply(card, entry, value)}
                onToggleDetail={() => toggleDetail(card)}
                replyRefs={(index) => (element) => {
                  if (element) replyEls.current.set(index, element);
                  else replyEls.current.delete(index);
                }}
              />
            </StackCard>
          ))}
        </div>
      )}

      <nav
        aria-label={t("webInbox.viewStack")}
        className="mt-11 flex h-11 w-full items-center justify-between gap-1 text-meta"
      >
        <FooterButton
          label={opened ? t("webInbox.toList") : t("webInbox.back")}
          keys={opened ? ["Esc"] : ["↑"]}
          disabled={!opened && (readOnlyLink || queue.length < 2)}
          onClick={() => (opened ? setOpened(null) : goBack())}
        />
        <FooterButton
          label={t("webInbox.undo")}
          keys={["Z"]}
          disabled={readOnlyLink}
          onClick={undo}
        />
        <FooterButton
          label={t("webInbox.open")}
          keys={active?.detail || inList ? ["D"] : ["O"]}
          disabled={!active || (!active.open && !active.detail && !inList)}
          onClick={() => {
            if (!active) return;
            if (inList) setOpened(active.key);
            else toggleDetail(active);
          }}
        />
        <FooterButton
          label={t("webInbox.next")}
          keys={["↓"]}
          disabled={!!opened || readOnlyLink || queue.length < 2}
          onClick={goNext}
        />
      </nav>

      <Dialog
        open={!!picker}
        onOpenChange={(open) => {
          if (!open && picker) {
            picker.done(undefined);
            setPicker(null);
          }
        }}
        title={t("webInbox.passOnTitle")}
        hideTitle
        animated={false}
        placement="top"
        className="w-[min(480px,calc(100vw-32px))] overflow-hidden"
      >
        {picker && (
          <PickerCommand
            kind="assignee"
            forward
            values={{ assignee: picker.current }}
            onSelect={(assignee) => {
              picker.done(assignee ?? null);
              setPicker(null);
            }}
          />
        )}
      </Dialog>

      {notedList}
    </div>
  );
}

function ViewSwitch({
  view,
  onChange,
}: {
  view: View;
  onChange: (view: View) => void;
}) {
  const t = useT();
  return (
    <div className="flex items-center rounded-full bg-fill-1 p-0.5 text-meta font-medium shadow-[inset_0_0_0_1px_var(--color-line)]">
      {(["stack", "list"] as const).map((entry) => (
        <button
          key={entry}
          type="button"
          aria-pressed={view === entry}
          onClick={() => onChange(entry)}
          className={cx(
            "press min-h-11 rounded-full px-4 outline-none transition-[background-color,color] duration-150 focus-visible:outline-2 focus-visible:outline-strom",
            view === entry
              ? "bg-fill-3 text-text"
              : "text-text-2 hover-fine:text-text",
          )}
        >
          {entry === "stack" ? t("webInbox.viewStack") : t("webInbox.viewList")}
        </button>
      ))}
    </div>
  );
}

function FooterButton({
  label,
  keys,
  disabled,
  onClick,
}: {
  label: string;
  keys: string[];
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="press flex min-h-11 min-w-11 flex-1 items-center justify-center gap-2 rounded-control px-2 font-medium text-text-2 outline-none transition-opacity hover-fine:text-text focus-visible:outline-2 focus-visible:outline-strom disabled:opacity-30"
    >
      <Kbd keys={keys} />
      {label}
    </button>
  );
}
