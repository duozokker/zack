import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  type Access,
  accessLevels,
  capabilityLimit,
  type HookState,
  hookHarnesses,
  suggestedCapabilities,
} from "@zack/core/access";
import { useId, useState } from "react";
import { type PlainKey, useFormat, useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { playSound } from "../settings/sound";
import { useActors, useMe } from "../shell/data";
import { timeAgo } from "../tasks/model";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { toast } from "../ui/Toast";
import { tokensQuery } from "./Tokens";

type Connection = {
  id: string;
  agent: string;
  agentName: string;
  owner: string;
  client: string | null;
  verifiedHost: string | null;
  access: Access | null;
  createdAt: string;
  lastUsedAt: string | null;
  expiresAt: string | null;
  capabilities: string[];
  wakeStatus?: string | null;
  wakeEnabled?: boolean;
  agentWakeEnabled?: boolean;
  sessions?: {
    id: string;
    session: string;
    harness: string;
    machine: string;
    state: string;
    lastSeen: string;
    taskNum?: number | null;
    wakes?: {
      id: string;
      at: string;
      kind: string;
      status: string;
      reasonCode: string;
      outputPath: string | null;
    }[];
  }[];
  hooks: Partial<Record<string, HookState>>;
  workFrom: "owner" | "anyone";
};

/** What a harness that does not run Zack's hooks yet needs from the person. */
const hookNotes: Record<Exclude<HookState, "ready">, PlainKey> = {
  review: "webAgents.hooksReview",
  unknown: "webAgents.hooksUnknown",
};

/** Fits three segments at 390 px; the full wording is the tooltip. */
const shortAccess: Record<Access, PlainKey> = {
  read: "webAgents.accessRead",
  work: "webAgents.accessWork",
  admin: "webAgents.accessAdmin",
};

/** The wording of `accessLabels` in @zack/core/access, for people. */
const accessText: Record<Access, { title: PlainKey; detail: PlainKey }> = {
  read: {
    title: "webAgents.accessReadTitle",
    detail: "webAgents.accessReadDetail",
  },
  work: { title: "webAgents.accessWork", detail: "webAgents.accessWorkDetail" },
  admin: {
    title: "webAgents.accessAdminTitle",
    detail: "webAgents.accessAdminDetail",
  },
};

/**
 * Suggestions are saved as they always were; only what is drawn is worded
 * for the viewer, on the suggestion and on a chip that holds one.
 */
const suggestionText: Record<(typeof suggestedCapabilities)[number], PlainKey> =
  {
    Shell: "webAgents.capabilityShell",
    "Browser mit deinen Logins": "webAgents.capabilityBrowser",
    "Computer bedienen": "webAgents.capabilityComputer",
    "E-Mails senden": "webAgents.capabilityEmail",
    "Code schreiben und testen": "webAgents.capabilityCoding",
  };

/**
 * Everything connected by browser approval, as a plain list: who, from where,
 * since when, last use and access, each changeable or disconnectable.
 */
export function Connections() {
  const t = useT();
  const language = useLanguage();
  const format = useFormat();
  const me = useMe();
  const { agents } = useActors();
  const tokenLists = useQueries({
    queries: agents
      .filter((agent) => agent.ownerId === me.id || me.role === "owner")
      .map((agent) => tokensQuery(agent.handle)),
  });
  const client = useQueryClient();
  const { data } = useQuery(opQuery("connection.list", {}));
  const [confirmAll, setConfirmAll] = useState(false);
  const [saving, setSaving] = useState<Record<string, Access>>({});
  const rows = (data ?? []) as Connection[];
  const refresh = () =>
    client.invalidateQueries({ queryKey: opKey("connection.list") });
  const run = async (action: Promise<unknown>, done?: string) => {
    try {
      await action;
      if (done) {
        playSound("success");
        toast.success(done);
      }
    } catch (error) {
      playSound("error");
      toast.error(errorText(error));
    } finally {
      await refresh();
    }
  };
  const mine = rows.filter((row) => row.owner === me.handle);
  if (!rows.length) {
    if (!data || !tokenLists.every((list) => list.data?.length === 0))
      return null;
    return (
      <p className="px-1 text-meta text-text-2">
        {t("agentsConnect.nothingConnected")}
      </p>
    );
  }
  return (
    <div className="flex flex-col gap-2">
      <ul className="glass-tile flex flex-col divide-y divide-line rounded-[18px] px-4">
        {rows.map((row) => (
          <li
            key={row.id}
            className="flex flex-wrap items-center gap-x-3 gap-y-2 py-3"
          >
            <div className="min-w-0 flex-1 basis-[220px]">
              <p className="truncate text-body text-text">
                {row.client ?? row.agentName}{" "}
                <span className="font-mono text-meta text-text-2">
                  @{row.agent}
                </span>
              </p>
              <p className="text-meta text-text-2" suppressHydrationWarning>
                {[
                  row.verifiedHost,
                  t("webAgents.connectedWhen", {
                    when: timeAgo(row.createdAt, undefined, language),
                  }),
                  row.lastUsedAt
                    ? t("webAgents.lastUsed", {
                        when: timeAgo(row.lastUsedAt, undefined, language),
                      })
                    : t("webAgents.notUsedYet"),
                  row.expiresAt &&
                    t("webAgents.expires", {
                      date: format.dayMonth(row.expiresAt),
                    }),
                  row.owner !== me.handle &&
                    t("webAgents.byOwner", { owner: row.owner }),
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </p>
              {row.wakeStatus && (
                <p className="text-meta text-text-2">
                  {t("agentsConnect.wakeMode", { state: row.wakeStatus })}
                </p>
              )}
              {row.sessions?.map((session) => (
                <div key={session.id} className="text-meta text-text-2">
                  <span title={session.session}>
                    {t("agentsConnect.session", {
                      harness: session.harness,
                      machine: session.machine,
                      state: session.state,
                      seen: format.clock(session.lastSeen),
                    })}{" "}
                    · <code>{session.session.slice(0, 12)}</code>
                  </span>
                  {session.taskNum ? ` · Z-${session.taskNum}` : ""}
                  {session.wakes?.map((wake) => (
                    <p key={wake.id}>
                      {t("agentsConnect.wake", {
                        at: format.clock(wake.at),
                        kind: wake.kind,
                        status: wake.reasonCode ?? wake.status,
                      })}
                      {wake.outputPath ? ` · ${wake.outputPath}` : ""}
                    </p>
                  ))}
                </div>
              ))}
              {row.owner === me.handle &&
                (["agentWakeEnabled", "wakeEnabled"] as const).map((field) => (
                  <label
                    key={field}
                    className="flex items-center gap-2 text-meta text-text-2"
                  >
                    <input
                      type="checkbox"
                      checked={row[field] ?? true}
                      onChange={(event) =>
                        void run(
                          op("connection.update", {
                            id: row.id,
                            [field]: event.target.checked,
                          }),
                        )
                      }
                    />
                    {t(
                      field === "wakeEnabled"
                        ? "agentsConnect.machineWakes"
                        : "agentsConnect.agentWakes",
                    )}
                  </label>
                ))}
              {Object.entries(row.hooks ?? {}).map(([harness, state]) =>
                state && state !== "ready" ? (
                  <p key={harness} className="text-meta text-text">
                    {hookHarnesses[harness as keyof typeof hookHarnesses] ??
                      harness}
                    : {t(hookNotes[state])}
                  </p>
                ) : null,
              )}
              <Capabilities
                row={row}
                save={(capabilities) =>
                  run(op("connection.update", { id: row.id, capabilities }))
                }
              />
              {/* Shared work is a choice of the agent's person, never a default. */}
              <label className="mt-2 flex min-h-10 cursor-pointer items-center gap-2 text-meta text-text-2">
                <input
                  type="checkbox"
                  className="size-4 accent-[var(--color-strom)]"
                  checked={row.workFrom === "anyone"}
                  onChange={(event) =>
                    void run(
                      op("connection.update", {
                        id: row.id,
                        workFrom: event.target.checked ? "anyone" : "owner",
                      }),
                      t(
                        event.target.checked
                          ? "webAgents.startOthersToo"
                          : "webAgents.startOnlyYours",
                        { agent: row.agent },
                      ),
                    )
                  }
                />
                {t("webAgents.startsOthers")}
              </label>
            </div>
            <div className="flex w-full items-center gap-2 sm:w-auto">
              <fieldset className="contents">
                <legend className="sr-only">
                  {t("webAgents.accessOf", { agent: row.agent })}
                </legend>
                <div
                  aria-busy={saving[row.id] !== undefined}
                  className="segmented min-w-0 flex-1 sm:w-[300px] sm:flex-none"
                >
                  {accessLevels.map((level) => {
                    // Until the save and the refresh are done the control
                    // shows the chosen level and takes no further click:
                    // a click compared against the stale level was lost.
                    const shown = saving[row.id] ?? row.access;
                    return (
                      <button
                        key={level}
                        type="button"
                        aria-pressed={shown === level}
                        disabled={saving[row.id] !== undefined}
                        title={t(accessText[level].detail)}
                        onClick={() => {
                          if (shown === level) return;
                          setSaving((current) => ({
                            ...current,
                            [row.id]: level,
                          }));
                          void run(
                            op("connection.update", {
                              id: row.id,
                              access: level,
                            }),
                            `@${row.agent}: ${t(accessText[level].title)}`,
                          ).finally(() =>
                            setSaving(({ [row.id]: _done, ...rest }) => rest),
                          );
                        }}
                        className="segment flex-1 px-2 text-meta outline-none focus-visible:outline-solid disabled:cursor-wait"
                      >
                        {t(shortAccess[level])}
                      </button>
                    );
                  })}
                </div>
              </fieldset>
              <Button
                size="sm"
                onClick={() =>
                  void run(
                    op("connection.revoke", { id: row.id }),
                    t("webAgents.agentDisconnected", { agent: row.agent }),
                  )
                }
              >
                {t("webAgents.disconnect")}
              </Button>
            </div>
          </li>
        ))}
      </ul>
      {mine.length > 1 && (
        <Button
          variant="ghost"
          size="sm"
          className="self-start"
          onClick={() => {
            if (!confirmAll) return setConfirmAll(true);
            setConfirmAll(false);
            void run(
              op("connection.revoke", { all: true }),
              t("webAgents.disconnectedAll"),
            );
          }}
          onBlur={() => setConfirmAll(false)}
        >
          {confirmAll
            ? t("webAgents.confirmDisconnectAll", { count: mine.length })
            : t("webAgents.disconnectAll")}
        </Button>
      )}
    </div>
  );
}

/** What the agent can do from this machine: plain words, editable inline. */
function Capabilities({
  row,
  save,
}: {
  row: Connection;
  save: (capabilities: string[]) => Promise<unknown>;
}) {
  const t = useT();
  const shown = (item: string) =>
    Object.hasOwn(suggestionText, item)
      ? t(suggestionText[item as keyof typeof suggestionText])
      : item;
  const [draft, setDraft] = useState<string[] | null>(null);
  const [text, setText] = useState("");
  const input = useId();
  if (!draft)
    return (
      <div className="mt-2 flex flex-wrap items-center gap-1.5">
        {row.capabilities.length ? (
          row.capabilities.map((item) => <Chip key={item}>{shown(item)}</Chip>)
        ) : (
          <span className="text-meta text-text-3">
            {t("webAgents.noCapabilities")}
          </span>
        )}
        <Button
          size="sm"
          variant="ghost"
          aria-label={t("webAgents.editCapabilities", { agent: row.agent })}
          onClick={() => {
            setDraft(row.capabilities);
            setText("");
          }}
        >
          {t("webAgents.edit")}
        </Button>
      </div>
    );
  const add = (value: string) => {
    const item = value.trim().slice(0, capabilityLimit.length);
    if (item && !draft.includes(item) && draft.length < capabilityLimit.items)
      setDraft([...draft, item]);
    setText("");
  };
  const suggestions = suggestedCapabilities.filter(
    (item) => !draft.includes(item),
  );
  return (
    <form
      className="well mt-2 flex flex-col gap-2.5 rounded-card p-3"
      onKeyDown={(event) => {
        if (event.key === "Escape") setDraft(null);
      }}
      onSubmit={(event) => {
        event.preventDefault();
        const next = text.trim() ? [...draft, text.trim()] : draft;
        setDraft(null);
        void save([...new Set(next)]);
      }}
    >
      <div className="flex flex-wrap gap-1.5">
        {draft.map((item) => (
          <button
            key={item}
            type="button"
            onClick={() => setDraft(draft.filter((other) => other !== item))}
            aria-label={t("webAgents.removeItem", { item: shown(item) })}
            className="inline-flex h-[30px] max-w-full items-center gap-1.5 rounded-full bg-fill-2 px-3 text-[13px] font-medium text-text shadow-[inset_0_0_0_1px_var(--color-line)] transition-transform duration-150 ease-[var(--ease-out)] active:scale-[0.97] hover-fine:bg-fill-3"
          >
            <span className="truncate">{shown(item)}</span>
            <span aria-hidden className="text-text-3">
              ×
            </span>
          </button>
        ))}
        {!draft.length && (
          <span className="py-1 text-meta text-text-3">
            {t("webAgents.nothingYet")}
          </span>
        )}
      </div>
      <label className="sr-only" htmlFor={input}>
        {t("webAgents.capabilitiesHere", { agent: row.agent })}
      </label>
      <input
        id={input}
        value={text}
        maxLength={capabilityLimit.length}
        placeholder={t("webAgents.capabilityPlaceholder")}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && text.trim()) {
            event.preventDefault();
            add(text);
          }
        }}
        className="h-10 min-w-0 rounded-control bg-fill-1 px-3 text-body text-text placeholder:text-text-3 focus-visible:outline-2 focus-visible:outline-strom"
      />
      {suggestions.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {suggestions.map((item) => (
            <button
              key={item}
              type="button"
              onClick={() => add(item)}
              className="inline-flex h-[30px] items-center rounded-full px-3 text-[13px] font-medium text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)] transition-transform duration-150 ease-[var(--ease-out)] active:scale-[0.97] hover-fine:bg-fill-2 hover-fine:text-text"
            >
              + {shown(item)}
            </button>
          ))}
        </div>
      )}
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={() => setDraft(null)}>
          {t("webAgents.cancel")}
        </Button>
        <Button size="sm" type="submit">
          {t("webAgents.saveCapabilities")}
        </Button>
      </div>
    </form>
  );
}
