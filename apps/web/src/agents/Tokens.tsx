import { useQuery, useQueryClient } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import { type FormEvent, useEffect, useState } from "react";
import { type Language, slot, useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { timeAgo } from "../tasks/model";
import { Button } from "../ui/Button";
import { FieldMessage, Input } from "../ui/Input";
import { IconCheck, IconCopy, IconKey, IconPlus } from "../ui/icons";
import { toast } from "../ui/Toast";
import { parseTime } from "../wiki/model";
import { useCopy } from "./copy";

const ago = (value: string, language: Language) =>
  timeAgo(new Date(parseTime(value)).toISOString(), undefined, language);

const tokenVariable = "ZACK_TOKEN";

export const tokensQuery = (actor?: string) =>
  opQuery("token.list", actor ? { actor } : {});

/**
 * The API tokens of one actor (an agent, or me with no `actor`): prefix,
 * age, last use; create (the secret shows exactly once), revoke after a
 * second click.
 */
export function Tokens({ actor }: { actor?: string }) {
  const t = useT();
  const language = useLanguage();
  const client = useQueryClient();
  const { data: tokens } = useQuery(tokensQuery(actor));
  const [adding, setAdding] = useState(false);
  const [fresh, setFresh] = useState<{ id: string; token: string } | null>(
    null,
  );
  const refresh = () =>
    client.invalidateQueries({ queryKey: opKey("token.list") });

  return (
    <div className="flex flex-col">
      {fresh && (
        <SecretOnce token={fresh.token} onDone={() => setFresh(null)} />
      )}
      <ul className="flex flex-col">
        {tokens?.map((token) => (
          <li
            key={token.id}
            className="group flex min-h-10 items-center gap-3 rounded-[10px] px-2 py-1 transition-colors duration-150 hover-fine:bg-fill-1"
          >
            <IconKey size={14} className="shrink-0 text-text-2" />
            <span className="min-w-0 flex-1 truncate text-meta font-medium text-text">
              {token.name}
            </span>
            <code className="font-mono text-[12px] text-text-3 max-sm:hidden">
              {token.prefix}…
            </code>
            <span
              className="shrink-0 text-right text-[12px] text-text-3 max-sm:hidden"
              suppressHydrationWarning
            >
              {token.lastUsedAt
                ? t("webAgents.used", { when: ago(token.lastUsedAt, language) })
                : t("webAgents.neverUsed")}
            </span>
            <Revoke
              name={token.name}
              onConfirm={async () => {
                try {
                  await op("token.revoke", { id: token.id });
                  toast(t("webAgents.tokenRevoked", { name: token.name }));
                } catch (error) {
                  toast.error(errorText(error));
                } finally {
                  void refresh();
                }
              }}
            />
          </li>
        ))}
      </ul>
      {adding ? (
        <NewToken
          onCancel={() => setAdding(false)}
          onCreate={async (name) => {
            const created = await op("token.create", {
              name,
              ...(actor ? { actor } : {}),
            });
            setAdding(false);
            setFresh({ id: created.id, token: created.token });
            void refresh();
          }}
        />
      ) : (
        <button
          type="button"
          onClick={() => setAdding(true)}
          className="press flex h-9 items-center gap-2.5 self-start rounded-full px-2 pr-3 text-meta font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-1 hover-fine:text-text focus-visible:outline-solid"
        >
          <IconPlus size={14} />
          {t("webAgents.createToken")}
        </button>
      )}
    </div>
  );
}

function Revoke({
  name,
  onConfirm,
}: {
  name: string;
  onConfirm: () => Promise<void>;
}) {
  const t = useT();
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(false), 4000);
    return () => clearTimeout(timer);
  }, [armed]);
  return (
    <Button
      size="sm"
      variant={armed ? "danger" : "ghost"}
      disabled={busy}
      aria-label={t(
        armed ? "webAgents.revokeConfirmLabel" : "webAgents.revokeLabel",
        { name },
      )}
      onBlur={() => setArmed(false)}
      onClick={async () => {
        if (!armed) return setArmed(true);
        setBusy(true);
        await onConfirm();
        setBusy(false);
        setArmed(false);
      }}
      className={
        armed
          ? undefined
          : "opacity-0 group-hover:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100"
      }
    >
      {t(armed ? "webAgents.reallyRevoke" : "webAgents.revoke")}
    </Button>
  );
}

function NewToken({
  onCreate,
  onCancel,
}: {
  onCreate: (name: string) => Promise<void>;
  onCancel: () => void;
}) {
  const t = useT();
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      await onCreate(name.trim());
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-1 pt-1">
      <div className="flex flex-wrap items-center gap-2">
        <Input
          autoFocus
          value={name}
          maxLength={fieldLimits.displayName}
          placeholder={t("webAgents.tokenNameExample")}
          aria-label={t("webAgents.tokenName")}
          onChange={(event) => {
            setName(event.target.value);
            setError(null);
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.stopPropagation();
              onCancel();
            }
          }}
          className="h-9 min-w-0 flex-1 text-meta pointer-coarse:text-base max-sm:basis-full"
        />
        <Button type="submit" disabled={!name.trim() || busy}>
          {t("webAgents.create")}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t("webAgents.cancel")}
        </Button>
      </div>
      <FieldMessage>{error}</FieldMessage>
    </form>
  );
}

/** The new token, shown exactly once. */
function SecretOnce({ token, onDone }: { token: string; onDone: () => void }) {
  const t = useT();
  const { copied, copy } = useCopy();
  return (
    <div className="mb-2 flex flex-col gap-2.5 rounded-[14px] bg-strom/10 p-3.5 shadow-[inset_0_0_0_1px_rgb(111_157_255/0.4)]">
      <p className="text-meta text-text">
        {t("webAgents.oneTimeToken", { variable: slot })
          .split(slot)
          .flatMap((part, index) =>
            index === 0
              ? [part]
              : [
                  <code key="variable" className="font-mono text-[12px]">
                    {tokenVariable}
                  </code>,
                  part,
                ],
          )}
      </p>
      <div className="flex items-center gap-2">
        <code className="well min-w-0 flex-1 overflow-x-auto rounded-[10px] px-3 py-2 font-mono text-[12.5px] whitespace-nowrap text-text select-all">
          {token}
        </code>
        <Button
          icon={copied ? <IconCheck /> : <IconCopy />}
          onClick={() => void copy(token)}
        >
          {copied ? t("agentsConnect.copied") : t("webAgents.copy")}
        </Button>
      </div>
      <Button size="sm" variant="ghost" onClick={onDone} className="self-end">
        {t("webAgents.done")}
      </Button>
    </div>
  );
}
