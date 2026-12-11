import { useFormat, useT } from "../i18n";

type HandoffTurn = {
  by: string;
  actorId: string;
  at: string;
  text: string;
  side: "asker" | "receiver" | "owner";
  final?: boolean;
};

/**
 * A hand-over's replies as one thread, in order: who wrote, as which side,
 * when, and the reply that settled it.
 */
export function HandoffThread({ turns }: { turns: HandoffTurn[] }) {
  const t = useT();
  const format = useFormat();
  return (
    <section className="grid gap-2 border-l-2 border-line pl-3">
      <p className="text-meta text-text-2">
        {t("handoffThread.title", { count: turns.length })}
      </p>
      <ol className="grid gap-2">
        {turns.map((turn) => (
          <li key={`${turn.at}-${turn.actorId}`} className="grid gap-0.5">
            <p className="text-meta text-text-2">
              @{turn.by} · {t("handoffThread.side", { side: turn.side })} ·{" "}
              {format.date(turn.at, {
                day: "numeric",
                month: "short",
                hour: "2-digit",
                minute: "2-digit",
              })}
              {turn.final ? ` · ${t("handoffThread.final")}` : ""}
            </p>
            <p className="whitespace-pre-wrap">{turn.text}</p>
          </li>
        ))}
      </ol>
    </section>
  );
}
