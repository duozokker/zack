import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { OpInput } from "@zack/core";
import { useState } from "react";
import { slot, useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { useAreaOn } from "../shell/areas";
import { useActors, useMe } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import type { TaskDetail } from "../tasks/model";
import { taskId, timeAgo } from "../tasks/model";
import { Button } from "../ui/Button";
import { field, Input } from "../ui/Input";
import { toast } from "../ui/Toast";

const workerQuery = { ...opQuery("worker.list", {}), refetchInterval: 15_000 };
const defaultsQuery = opQuery("worker.defaults", {});
const installCommand = "zack runner install";
type Selection = NonNullable<OpInput<"worker.assign">["selection"]>;
type WorkerState = OpInput<"worker.control">["state"];

export function WorkerList() {
  const t = useT();
  const language = useLanguage();
  const dateText = (date: string) => timeAgo(date, undefined, language);
  const { data: workers = [] } = useQuery(workerQuery);
  const { data: defaults } = useQuery(defaultsQuery);
  const { agents, byId } = useActors();
  const me = useMe();
  const client = useQueryClient();
  const open = useOpenTask();
  const change = useMutation({
    mutationFn: (input: OpInput<"worker.control">) =>
      op("worker.control", input),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: opKey("worker.list") }),
    onError: (error) => toast.error(errorText(error)),
  });
  const save = useMutation({
    mutationFn: (input: OpInput<"worker.set-default">) =>
      op("worker.set-default", input),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: opKey("worker.defaults") }),
    onError: (error) => toast.error(errorText(error)),
  });
  const [confirm, setConfirm] = useState<string>();
  const current = defaults?.personal ?? defaults?.workspace;
  function setState(workerId: string, state: WorkerState) {
    if (state === "disconnected" && confirm !== workerId) {
      setConfirm(workerId);
      return;
    }
    setConfirm(undefined);
    change.mutate({ workerId, state });
  }
  return (
    <div className="flex flex-col gap-3">
      {!workers.length && (
        <p className="text-meta text-text-2">
          {t("webAgents.noMachine", { command: slot })
            .split(slot)
            .flatMap((part, index) =>
              index === 0
                ? [part]
                : [<code key="command">{installCommand}</code>, part],
            )}
        </p>
      )}
      {workers.map((worker) => (
        <article
          key={worker.id}
          className="glass-tile flex flex-col gap-1 rounded-[18px] p-3 break-words"
        >
          <h3 className="font-medium text-text">
            {worker.machine}{" "}
            <span className="text-meta text-text-2">· @{worker.handle}</span>
          </h3>
          <p className="text-meta text-text-2">
            {t("webAgents.workerStatus", {
              status: t(
                worker.state === "disconnected"
                  ? "webAgents.disconnected"
                  : worker.state === "paused"
                    ? "webAgents.paused"
                    : worker.online
                      ? "webAgents.online"
                      : "webAgents.offline",
              ),
              platform: worker.platform,
              version: worker.version,
            })}
          </p>
          <p className="text-meta text-text-2" suppressHydrationWarning>
            {worker.online
              ? t("webAgents.onlineSince", {
                  time: dateText(worker.onlineSince),
                })
              : t("webAgents.lastOnline", { time: dateText(worker.lastSeen) })}
          </p>
          <p className="text-meta text-text-2">
            {t("webAgents.workerCapacity", {
              harnesses:
                worker.harnesses.join(", ") || t("webAgents.noHarness"),
              parallel: worker.concurrency,
              daily: worker.dailyCap,
              folders: worker.allowedDirectories,
            })}
          </p>
          {Object.values(worker.capabilities).flat().length > 0 && (
            <p className="text-meta text-text-2">
              {[...new Set(Object.values(worker.capabilities).flat())].join(
                ", ",
              )}
            </p>
          )}
          {worker.updateProblems.map((problem) => (
            <p key={problem} className="text-meta text-bernstein">
              {t(
                problem === "insecure"
                  ? "webAgents.updatesNeedHttps"
                  : problem === "skill"
                    ? "webAgents.skillUpdateFailed"
                    : "webAgents.cliUpdateFailed",
              )}
            </p>
          ))}
          {worker.tasks.length > 0 && (
            <div className="flex flex-wrap gap-1">
              {worker.tasks.map((task) => (
                <Button
                  key={task}
                  size="sm"
                  variant="ghost"
                  onClick={() => open(task)}
                >
                  {taskId(task)}
                </Button>
              ))}
            </div>
          )}
          {worker.controls && worker.state !== "disconnected" && (
            <div className="flex flex-wrap gap-1">
              <Button
                size="sm"
                variant="ghost"
                disabled={change.isPending}
                onClick={() =>
                  setState(
                    worker.id,
                    worker.state === "paused" ? "ready" : "paused",
                  )
                }
              >
                {t(
                  worker.state === "paused"
                    ? "webAgents.resume"
                    : "webAgents.pause",
                )}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={change.isPending}
                onClick={() => setState(worker.id, "disconnected")}
              >
                {t(
                  confirm === worker.id
                    ? "webAgents.confirmDisconnect"
                    : "webAgents.disconnect",
                )}
              </Button>
            </div>
          )}
        </article>
      ))}
      {me.kind === "human" && agents.length > 0 && (
        <details className="glass-tile rounded-[18px] p-3 text-meta text-text-2">
          <summary className="cursor-pointer">
            {t("webAgents.defaultForAgentTasks")}
            {current &&
              ` · @${byId.get(current.agentId)?.handle ?? "?"} · ${current.harness}`}
          </summary>
          <form
            className="mt-3 grid gap-2 sm:grid-cols-2"
            onSubmit={(event) => {
              event.preventDefault();
              const data = new FormData(event.currentTarget);
              const scope =
                data.get("scope") === "workspace" ? "workspace" : "personal";
              const agent = String(data.get("agent") ?? "");
              const selection = agent
                ? {
                    agent,
                    harness: String(data.get("harness") ?? ""),
                    model: String(data.get("model") || "") || undefined,
                    effort: String(data.get("effort") || "") || undefined,
                  }
                : null;
              save.mutate({ scope, selection });
            }}
          >
            <select
              aria-label={t("webAgents.appliesTo")}
              className={`${field} h-11`}
              name="scope"
            >
              <option value="personal">{t("webAgents.forYou")}</option>
              {me.role === "owner" && (
                <option value="workspace">{t("webAgents.forWorkspace")}</option>
              )}
            </select>
            <select
              aria-label={t("webAgents.defaultAgent")}
              className={`${field} h-11`}
              name="agent"
              defaultValue={current ? byId.get(current.agentId)?.handle : ""}
            >
              <option value="">{t("webAgents.noDefault")}</option>
              {agents
                .filter((agent) => !agent.disabledAt)
                .map((agent) => (
                  <option key={agent.id} value={agent.handle}>
                    {agent.handle}
                  </option>
                ))}
            </select>
            <Input
              aria-label={t("webAgents.harness")}
              name="harness"
              defaultValue={current?.harness ?? "claude"}
              list="runner-harnesses"
            />
            <datalist id="runner-harnesses">
              {[
                ...new Set([
                  "claude",
                  "codex",
                  "gemini",
                  "t3",
                  ...workers.flatMap(({ harnesses }) => harnesses),
                ]),
              ].map((name) => (
                <option key={name} value={name} />
              ))}
            </datalist>
            <Input
              aria-label={t("webAgents.model")}
              name="model"
              placeholder={t("webAgents.optionalModel")}
              defaultValue={current?.model}
            />
            <Input
              aria-label={t("webAgents.effort")}
              name="effort"
              placeholder={t("webAgents.optionalEffort")}
              defaultValue={current?.effort}
            />
            <Button type="submit" disabled={save.isPending}>
              {t("webAgents.save")}
            </Button>
          </form>
        </details>
      )}
    </div>
  );
}

export function WorkerDelivery(props: { agent: string }) {
  return useAreaOn("runner") ? <WorkerDeliveryContent {...props} /> : null;
}

function WorkerDeliveryContent({ agent }: { agent: string }) {
  const t = useT();
  const client = useQueryClient();
  const { data } = useQuery(opQuery("worker.delivery-settings", {}));
  const delivery = data?.find((row) => row.agent === agent)?.delivery;
  const [mode, setMode] = useState<OpInput<"worker.delivery">["mode"]>();
  const selectedMode = mode ?? delivery?.mode ?? "runner";
  const save = useMutation({
    mutationFn: (input: OpInput<"worker.delivery">) =>
      op("worker.delivery", input),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: opKey("worker.delivery-settings") }),
    onError: (error) => toast.error(errorText(error)),
  });
  return (
    <details className="px-2 py-2 text-meta text-text-2">
      <summary className="cursor-pointer">
        {t("webAgents.delivery", {
          mode:
            delivery?.mode === "slack"
              ? "Slack"
              : t(
                  delivery?.mode === "webhook"
                    ? "webAgents.webhook"
                    : "webAgents.runner",
                ),
        })}
      </summary>
      <form
        className="mt-2 grid gap-2 sm:grid-cols-2"
        onSubmit={(event) => {
          event.preventDefault();
          const data = new FormData(event.currentTarget);
          save.mutate({
            agent,
            mode: selectedMode,
            destination: String(data.get("destination") || "") || undefined,
            slackUser: String(data.get("slackUser") || "") || undefined,
          });
        }}
      >
        <select
          aria-label={t("webAgents.deliveryMode")}
          className={`${field} h-11`}
          value={selectedMode}
          onChange={(event) =>
            setMode(event.target.value as NonNullable<typeof mode>)
          }
        >
          <option value="runner">{t("webAgents.runner")}</option>
          <option value="webhook">{t("webAgents.webhook")}</option>
          <option value="slack">{t("webAgents.slackMention")}</option>
        </select>
        {selectedMode !== "runner" && (
          <Input
            key={selectedMode}
            required
            name="destination"
            aria-label={t("webAgents.destination")}
            placeholder={t(
              selectedMode === "slack"
                ? "webAgents.slackChannel"
                : "webAgents.webhookName",
            )}
            defaultValue={
              delivery?.mode === selectedMode ? delivery.destination : ""
            }
          />
        )}
        {selectedMode === "slack" && (
          <Input
            required
            name="slackUser"
            aria-label={t("webAgents.botUserId")}
            placeholder={t("webAgents.botUserId")}
            defaultValue={delivery?.slackUser}
          />
        )}
        <Button type="submit" size="sm" disabled={save.isPending}>
          {t("webAgents.save")}
        </Button>
      </form>
    </details>
  );
}

export function TaskDispatch(props: { task: TaskDetail }) {
  return useAreaOn("runner") ? <TaskDispatchContent {...props} /> : null;
}

function TaskDispatchContent({ task }: { task: TaskDetail }) {
  const t = useT();
  const { data: workers = [] } = useQuery(workerQuery);
  const { data: defaults } = useQuery(defaultsQuery);
  const { data: runs = [] } = useQuery({
    ...opQuery("run.list", { task: task.num }),
    refetchInterval: 15_000,
  });
  const me = useMe();
  const { byId } = useActors();
  const client = useQueryClient();
  const [picking, setPicking] = useState(false);
  const assign = useMutation({
    mutationFn: (selection?: Selection) =>
      op("worker.assign", { task: task.num, selection }),
    onSuccess: () => {
      setPicking(false);
      return client.invalidateQueries({ queryKey: ["op"] });
    },
    onError: (error) => toast.error(errorText(error)),
  });
  if (
    me.kind !== "human" ||
    task.weight !== "easy" ||
    !["todo", "backlog", "doing"].includes(task.status)
  )
    return null;
  const active = runs.find((run) => run.active);
  const pref = task.runPreference;
  const target =
    pref &&
    workers.find(
      (worker) =>
        worker.agentId === pref.agentId &&
        worker.harnesses.includes(pref.harness) &&
        (pref.workerId
          ? worker.id === pref.workerId
          : worker.online && worker.state === "ready"),
    );
  const label =
    target?.machine ??
    (pref ? (byId.get(pref.agentId)?.handle ?? "Agent") : null);
  const available = workers.filter(
    (worker) => worker.online && worker.state === "ready",
  );
  const defaultSelection = defaults?.personal ?? defaults?.workspace;
  return (
    <section
      className="flex flex-col gap-2 text-meta text-text-2"
      aria-label={t("webAgents.assignAgent")}
    >
      {active ? (
        <p>
          {active.machine
            ? t(
                active.state === "needs_input"
                  ? "webAgents.waitingForReplyOn"
                  : "webAgents.runningNowOn",
                { machine: active.machine },
              )
            : t(
                active.state === "needs_input"
                  ? "webAgents.waitingForReply"
                  : "webAgents.runningNow",
              )}
        </p>
      ) : (
        label && (
          <p>
            {task.blocker
              ? t("webAgents.blocked")
              : task.agentDelivery
                ? t("webAgents.notifiedVia", {
                    name: label,
                    channel:
                      task.agentDelivery === "slack"
                        ? "Slack"
                        : t("webAgents.webhook"),
                  })
                : task.status === "backlog"
                  ? t("webAgents.missedDispatch", { name: label })
                  : target?.online && target.state === "ready"
                    ? t("webAgents.scheduledOn", { name: label })
                    : t("webAgents.waitingForOnline", { name: label })}
          </p>
        )
      )}
      {!active && !task.blocker && (!task.options?.length || !!task.answer) && (
        <div className="flex flex-wrap gap-2">
          <Button
            size="sm"
            variant="ghost"
            disabled={assign.isPending}
            onClick={() => {
              if (defaultSelection) assign.mutate(undefined);
              else setPicking(!picking);
            }}
          >
            {t("webAgents.shouldAgentDoThis")}
          </Button>
          {defaultSelection && (
            <Button
              size="sm"
              variant="ghost"
              aria-expanded={picking}
              onClick={() => setPicking(!picking)}
            >
              {t("webAgents.chooseMachine")}
            </Button>
          )}
        </div>
      )}
      {picking && !active && (
        <div className="flex flex-wrap gap-1">
          {available.flatMap((worker) =>
            worker.harnesses.map((harness) => (
              <Button
                key={`${worker.id}/${harness}`}
                size="sm"
                variant="ghost"
                disabled={assign.isPending}
                onClick={() =>
                  assign.mutate({
                    agent: worker.handle,
                    workerId: worker.id,
                    harness,
                  })
                }
              >
                {worker.machine} · {harness}
              </Button>
            )),
          )}
          {!available.some((worker) => worker.harnesses.length) && (
            <p>{t("webAgents.noMachineOnline")}</p>
          )}
        </div>
      )}
    </section>
  );
}
