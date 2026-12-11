import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import {
  type FormEvent,
  type KeyboardEvent,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import { useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { slugify } from "../projects/data";
import { handlePattern, handleRule } from "../settings/Settings";
import { useActors, useMe } from "../shell/data";
import { InlineText, useTextFields } from "../tasks/panel/Editors";
import { Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import { FieldMessage, Input } from "../ui/Input";
import { IconMore, IconPlus } from "../ui/icons";
import { Menu } from "../ui/Menu";
import { toast } from "../ui/Toast";
import { AgentProfile } from "./AgentProfile";
import { Tokens } from "./Tokens";
import { WorkerDelivery } from "./Workers";

/**
 * My agents (the owner sees every agent), each with its tokens, plus an
 * inline form to create one.
 */
/** Every agent, the switched-off ones too: they can be switched back on. */
export const allAgentsQuery = opQuery("actor.list", {
  kind: "agent",
  disabled: true,
});

export function AgentList({ requested }: { requested: boolean }) {
  const t = useT();
  const me = useMe();
  const { byId } = useActors();
  const agents = useQuery(allAgentsQuery).data ?? [];
  const client = useQueryClient();
  // One leave guard for every agent's name on the page.
  const names = useTextFields();
  const update = async (
    handle: string,
    change: { name?: string; disabled?: boolean },
    done?: string,
  ) => {
    try {
      await op("actor.update", { handle, ...change });
      await client.invalidateQueries({ queryKey: opKey("actor.list") });
      if (done) toast(done);
    } catch (error) {
      toast.error(errorText(error));
      throw error;
    }
  };
  const [adding, setAdding] = useState(false);
  const addButton = useRef<HTMLButtonElement>(null);
  /** The form is gone: keep the keyboard on the page, not on <body>. */
  const doneAdding = () => {
    setAdding(false);
    requestAnimationFrame(() => addButton.current?.focus());
  };
  const navigate = useNavigate({ from: "/agents" });
  useShortcut("agent.new", () => setAdding(true));
  useEffect(() => {
    if (!requested) return;
    setAdding(true);
    void navigate({
      search: (previous) => ({ ...previous, neu: undefined }),
      replace: true,
      resetScroll: false,
    });
  }, [requested, navigate]);
  const visible = agents.filter(
    (agent) => agent.ownerId === me.id || me.role === "owner",
  );
  const mine = visible.filter((agent) => agent.ownerId === me.id);
  const others = visible.filter((agent) => agent.ownerId !== me.id);

  return (
    <div className="flex flex-col gap-3">
      {names.dialog}
      {visible.length === 0 && !adding && (
        <EmptyState
          className="min-h-32 rounded-[18px] border border-dashed border-line-strong"
          action={
            <Button
              icon={<IconPlus />}
              shortcut="agent.new"
              onClick={() => setAdding(true)}
            >
              {t("webAgents.createAgent")}
            </Button>
          }
        >
          {t("webAgents.noAgents")}
        </EmptyState>
      )}
      {[...mine, ...others].map((agent) => {
        const owner = agent.ownerId ? byId.get(agent.ownerId) : undefined;
        return (
          <article
            key={agent.id}
            className="glass-tile rounded-[18px] px-3 pt-3.5 pb-2"
          >
            <header
              className={cx(
                "flex items-center gap-3 px-2 pb-2",
                agent.disabledAt && "opacity-60",
              )}
            >
              <Avatar actor={agent} size="md" />
              <div className="min-w-0 flex-1">
                <p className="flex min-w-0 items-baseline gap-1.5">
                  <span className="max-w-[70%] shrink-0 truncate font-mono text-[14.5px] font-medium text-text">
                    {agent.handle}
                  </span>
                  <span className="min-w-0 truncate text-meta text-text-2">
                    ·{" "}
                    {agent.disabledAt
                      ? t("webAgents.switchedOff")
                      : owner && owner.id !== me.id
                        ? t("webAgents.ownedBy", { name: owner.name })
                        : owner
                          ? t("webAgents.ownedByYou")
                          : t("webAgents.noOwner")}
                  </span>
                </p>
                <InlineText
                  fields={names.fields}
                  name={agent.handle}
                  label={t("webAgents.nameOf", { handle: agent.handle })}
                  value={agent.name}
                  placeholder={t("webAgents.name")}
                  // The field itself says why a rename failed.
                  onSave={async (name) => {
                    await op("actor.update", { handle: agent.handle, name });
                    await client.invalidateQueries({
                      queryKey: opKey("actor.list"),
                    });
                  }}
                  className="text-meta text-text-2"
                />
              </div>
              <Menu
                label={t("webAgents.moreFor", { handle: agent.handle })}
                trigger={<Button variant="ghost" square icon={<IconMore />} />}
                items={[
                  agent.disabledAt
                    ? {
                        label: t("webAgents.turnOnAgain"),
                        onSelect: () =>
                          void update(
                            agent.handle,
                            { disabled: false },
                            t("webAgents.agentOnAgain", {
                              handle: agent.handle,
                            }),
                          ),
                      }
                    : {
                        label: t("webAgents.turnOff"),
                        onSelect: () =>
                          void update(
                            agent.handle,
                            { disabled: true },
                            t("webAgents.agentOff", { handle: agent.handle }),
                          ),
                      },
                ]}
              />
            </header>
            {owner?.id === me.id && (
              <AgentProfile
                handle={agent.handle}
                profile={agent.capabilityProfile}
                policy={agent.actionPolicy}
                preset={me.autonomyPreset ?? "safe"}
              />
            )}
            <Tokens actor={agent.handle} />
            <WorkerDelivery agent={agent.handle} />
          </article>
        );
      })}
      {adding ? (
        <NewAgent onDone={doneAdding} />
      ) : (
        visible.length > 0 && (
          <Button
            ref={addButton}
            variant="ghost"
            icon={<IconPlus />}
            shortcut="agent.new"
            onClick={() => setAdding(true)}
            className="self-start"
          >
            {t("webAgents.createAgent")}
          </Button>
        )
      )}
    </div>
  );
}

function NewAgent({ onDone }: { onDone: () => void }) {
  const t = useT();
  const me = useMe();
  const actors = useActors();
  const client = useQueryClient();
  const [name, setName] = useState("");
  /** Typed by the user; until then the handle follows the name. */
  const [typedHandle, setTypedHandle] = useState<string | null>(null);
  const taken = new Set(actors.list.map((actor) => actor.handle));
  const handle =
    typedHandle ?? slugify(name.trim() || `claude-${me.handle}`, taken);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const handleId = useId();
  const nameId = useId();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    if (!handlePattern.test(handle)) return setError(t(handleRule));
    if (taken.has(handle)) return setError(t("webAgents.handleTaken"));
    setBusy(true);
    setError(null);
    try {
      await op("agent.create", {
        handle,
        ...(name.trim() ? { name: name.trim() } : {}),
      });
      await client.invalidateQueries({ queryKey: opKey("actor.list") });
      onDone();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };
  const cancelOnEscape = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      onDone();
    }
  };
  return (
    <form
      onSubmit={submit}
      className="glass-tile flex flex-col gap-3 rounded-[18px] p-4"
    >
      <div className="grid grid-cols-2 gap-3 max-sm:grid-cols-1">
        <div className="flex flex-col gap-1.5">
          <label htmlFor={nameId} className="text-meta font-medium text-text-2">
            {t("webAgents.name")}
          </label>
          <Input
            id={nameId}
            autoFocus
            value={name}
            maxLength={fieldLimits.displayName}
            placeholder={t("webAgents.nameExample")}
            onChange={(event) => {
              setName(event.target.value);
              setError(null);
            }}
            onKeyDown={cancelOnEscape}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor={handleId}
            className="text-meta font-medium text-text-2"
          >
            {t("webAgents.handle")}
          </label>
          <Input
            id={handleId}
            value={handle}
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            onChange={(event) =>
              setTypedHandle(
                event.target.value.toLowerCase().replace(/\s/g, "-"),
              )
            }
            onKeyDown={cancelOnEscape}
            className="font-mono text-[14px]"
          />
        </div>
      </div>
      <FieldMessage>{error}</FieldMessage>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onDone}>
          {t("webAgents.cancel")}
        </Button>
        <Button type="submit" disabled={busy || !handle}>
          {t("webAgents.create")}
        </Button>
      </div>
    </form>
  );
}
