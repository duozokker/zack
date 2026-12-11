import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { renderRequestCopy, renderSshApproval } from "@zack/core/inbox-copy";
import { fieldLimits } from "@zack/core/text-limits";
import { useState } from "react";
import { AutonomyLabel } from "../agents/Autonomy";
import { type PlainKey, useFormat, useLanguage, useT } from "../i18n";
import { errorText, op, opQuery } from "../lib/api";
import { useActors, useMe } from "../shell/data";
import { Button } from "../ui/Button";
import { HandoffThread } from "./HandoffThread";

const dateTime: Intl.DateTimeFormatOptions = {
  dateStyle: "short",
  timeStyle: "short",
  timeZone: "Europe/Berlin",
};

/** A hand-over's state, as the log names it. */
const handoffStatus: Record<string, PlainKey> = {
  submitted: "webInbox.statusSubmitted",
  working: "webInbox.statusWorking",
  input_required: "webInbox.statusInputRequired",
  completed: "webInbox.statusCompleted",
  rejected: "webInbox.statusRejected",
  canceled: "webInbox.statusCanceled",
  failed: "webInbox.deadlinePassed",
};

export function RequestLog({ task }: { task?: number }) {
  const { data } = useQuery(
    opQuery(
      "request.list",
      task === undefined ? { open: true, limit: 50 } : { task },
    ),
  );
  const language = useLanguage();
  const t = useT();
  const format = useFormat();
  const fullDate = (at: string) => format.date(at, dateTime);
  const rows =
    data?.requests.map((row) =>
      renderSshApproval(renderRequestCopy(row, language), language),
    ) ?? [];
  if (!rows.length)
    return task === undefined ? (
      <p className="text-text-2">{t("webInbox.noOpenRequests")}</p>
    ) : null;
  return (
    <section className="grid gap-2">
      {task !== undefined && (
        <h3 className="font-semibold">{t("webInbox.requests")}</h3>
      )}
      <ul className="grid gap-2">
        {rows.map((row) => (
          <li
            key={row.id}
            className="glass-tile rounded-[14px] p-3 wrap-anywhere"
          >
            <Link to="/inbox" search={{ r: row.id }} className="font-semibold">
              {row.question.question}
            </Link>
            <p className="text-meta text-text-2">
              @{row.from} · {row.to ? `@${row.to}` : t("webInbox.toYou")} ·{" "}
              {fullDate(row.createdAt)}
              {row.state === "fallback"
                ? ` · ${t("webInbox.deadlinePassed")}`
                : row.state === "pending" && !row.decision
                  ? ` · ${t("webInbox.waiting")}`
                  : ""}
            </p>
            {row.question.withdrawal && (
              <p>
                {t("webInbox.withdrawnBy", {
                  by: row.question.withdrawal.by,
                  reason: row.question.withdrawal.reason,
                })}
              </p>
            )}
            {row.answer && <p>{row.answer}</p>}
            {row.evidence && (
              <p className="text-meta text-text-2">
                {t("webInbox.evidenceLine", { evidence: row.evidence })}
              </p>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

export function HandoffLog() {
  const me = useMe();
  const language = useLanguage();
  const t = useT();
  const format = useFormat();
  const fullDate = (at: string) => format.date(at, dateTime);
  const actors = useActors();
  const client = useQueryClient();
  const [outgoing, setOutgoing] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [reason, setReason] = useState("");
  const [cursors, setCursors] = useState<string[]>([]);
  const before = cursors.at(-1);
  const {
    data,
    isPending,
    isError,
    error: dataError,
  } = useQuery(
    opQuery("request.list", {
      ...(outgoing ? { outgoing: true } : { handoffs: true }),
      limit: 15,
      before,
    }),
  );
  const stop = useMutation({
    mutationFn: (input: { id: string; reason?: string }) =>
      op("request.stop", input),
    onSuccess: async () => {
      setEditing(null);
      setReason("");
      await client.invalidateQueries({ queryKey: ["op"] });
    },
  });
  return (
    <>
      <div className="flex flex-wrap gap-2">
        {(
          [
            ["webInbox.handovers", false],
            ["webInbox.ownOpenRequests", true],
          ] as const
        ).map(([label, mode]) => (
          <Button
            key={label}
            aria-pressed={outgoing === mode}
            onClick={() => {
              setOutgoing(mode);
              setCursors([]);
              setEditing(null);
              setReason("");
              stop.reset();
            }}
          >
            {t(label)}
          </Button>
        ))}
      </div>
      {isError && <p role="alert">{errorText(dataError)}</p>}
      {isPending && <p>{t("webInbox.loadingRequests")}</p>}
      {data && !data.requests.length && (
        <p className="text-text-2">
          {outgoing
            ? t("webInbox.noOwnOpenRequests")
            : t("webInbox.noHandovers")}
        </p>
      )}
      <ul className="grid gap-2">
        {data?.requests.map((request) => {
          const row = renderRequestCopy(request, language);
          const canStop =
            [row.ownerId, row.reviewerId].includes(me.id) &&
            !row.stoppedAt &&
            (row.state === "pending" ||
              (row.state === "answered" &&
                (row.secretRef || row.handoff?.slot) &&
                row.decision !== "denied" &&
                !row.closedAt));
          const statusKey = handoffStatus[row.status];
          const status = statusKey ? t(statusKey) : undefined;
          return (
            <li
              key={row.id}
              className="glass-tile grid gap-1 rounded-[14px] p-3 wrap-anywhere"
            >
              {outgoing ? (
                <span className="font-semibold">{row.question.question}</span>
              ) : (
                <Link
                  to="/inbox"
                  search={{ r: row.id }}
                  className="font-semibold"
                >
                  {row.question.question}
                </Link>
              )}
              <p className="text-meta text-text-2">
                @{row.from}
                {row.to
                  ? ` → @${row.to}`
                  : !row.handoff && actors.byId.get(row.ownerId)
                    ? ` → @${actors.byId.get(row.ownerId)?.handle}`
                    : ""}{" "}
                · {row.question.withdrawal ? t("webInbox.withdrawn") : status} ·{" "}
                {fullDate(row.createdAt)}
              </p>
              {row.autonomy && (
                <p className="text-meta text-text-2">
                  <AutonomyLabel preset={row.autonomy} />
                </p>
              )}
              {row.handoff?.slot && (
                <p className="text-meta text-text-2">
                  {t("webInbox.destinationSlot", { slot: row.handoff.slot })}
                </p>
              )}
              {!row.handoff?.slot && row.handoff?.form === "credential" && (
                <p className="text-meta text-text-2">
                  {t("webInbox.destinationPrivate", { from: row.from })}
                </p>
              )}
              {row.question.withdrawal && (
                <p>
                  {t("webInbox.withdrawnBy", {
                    by: row.question.withdrawal.by,
                    reason: row.question.withdrawal.reason,
                  })}
                </p>
              )}
              {row.handoff?.thread?.length ? (
                <HandoffThread turns={row.handoff.thread} />
              ) : null}
              {row.answer && !row.handoff?.thread?.at(-1)?.final && (
                <p>{row.answer}</p>
              )}
              {row.evidence && (
                <p className="text-meta text-text-2">{row.evidence}</p>
              )}
              {outgoing &&
                (editing === row.id ? (
                  <form
                    className="grid gap-2"
                    onSubmit={(event) => {
                      event.preventDefault();
                      if (reason.trim())
                        stop.mutate({ id: row.id, reason: reason.trim() });
                    }}
                  >
                    <label className="grid gap-1">
                      {t("webInbox.withdrawReason")}
                      <input
                        required
                        maxLength={fieldLimits.requestStopReason}
                        value={reason}
                        onChange={(event) => setReason(event.target.value)}
                        className="rounded-control bg-fill-1 px-3 py-2"
                      />
                    </label>
                    <div className="flex gap-2">
                      <Button
                        type="submit"
                        disabled={!reason.trim() || stop.isPending}
                      >
                        {t("webInbox.confirmWithdraw")}
                      </Button>
                      <Button type="button" onClick={() => setEditing(null)}>
                        {t("webInbox.cancel")}
                      </Button>
                    </div>
                  </form>
                ) : (
                  <Button
                    onClick={() => {
                      setEditing(row.id);
                      setReason("");
                      stop.reset();
                    }}
                  >
                    {t("webInbox.withdraw")}
                  </Button>
                ))}
              {!outgoing && canStop && (
                <Button
                  className="min-h-10 justify-self-start"
                  disabled={stop.isPending}
                  onClick={() => stop.mutate({ id: row.id })}
                >
                  {row.state === "pending"
                    ? t("webInbox.stop")
                    : t("webInbox.blockDelivery")}
                </Button>
              )}
              {stop.isError && stop.variables?.id === row.id && (
                <p role="alert">{errorText(stop.error)}</p>
              )}
            </li>
          );
        })}
      </ul>
      {(before || data?.before) && (
        <div className="flex gap-2">
          {before && (
            <Button onClick={() => setCursors(cursors.slice(0, -1))}>
              {t("webInbox.newer")}
            </Button>
          )}
          {data?.before && (
            <Button
              onClick={() => {
                if (data?.before) setCursors([...cursors, data.before]);
              }}
            >
              {t("webInbox.older")}
            </Button>
          )}
        </div>
      )}
    </>
  );
}
