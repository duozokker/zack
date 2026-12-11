import { type Language, type PlainKey, t } from "@zack/i18n";

// Short labels for progress lines and buttons, in the language of the person
// they are shown to (the requester). The German is the original wording.
const statusName: Record<string, PlainKey> = {
  draft: "serverSlack.statusDraft",
  backlog: "serverSlack.statusBacklog",
  todo: "serverSlack.statusTodo",
  doing: "serverSlack.statusDoing",
  review: "serverSlack.statusReview",
  done: "serverSlack.statusDone",
  trash: "serverSlack.statusTrash",
};

const reading: Record<string, PlainKey> = {
  prime: "serverAgentLabels.readPrime",
  search: "serverAgentLabels.readSearch",
  me: "serverAgentLabels.readMe",
  "actor.list": "serverAgentLabels.readTeam",
  "task.get": "serverAgentLabels.readTask",
  "task.list": "serverAgentLabels.readTasks",
  "task.links": "serverAgentLabels.readLinks",
  "task.tags": "serverAgentLabels.readTags",
  "task.next": "serverAgentLabels.readNext",
  "comment.list": "serverAgentLabels.readComments",
  "inbox.list": "serverAgentLabels.readInbox",
  "project.list": "serverAgentLabels.readProjects",
  "project.get": "serverAgentLabels.readProject",
  "timeline.list": "serverAgentLabels.readTimeline",
  "doc.list": "serverAgentLabels.readWiki",
  "doc.get": "serverAgentLabels.readWikiPage",
  "doc.history": "serverAgentLabels.readWikiHistory",
  "source.list": "serverAgentLabels.readSources",
  "source.get": "serverAgentLabels.readSource",
  "history.list": "serverAgentLabels.readHistory",
  "time.parse": "serverAgentLabels.readDate",
};

const ref = (value: unknown) =>
  value === undefined || value === null
    ? ""
    : `Z-${String(value).replace(/^z-/i, "")}`;
const clip = (value: unknown, max = 60) => {
  const text = String(value ?? "")
    .replace(/\s+/g, " ")
    .trim();
  return Array.from(text).length > max
    ? `${Array.from(text)
        .slice(0, max - 1)
        .join("")}…`
    : text;
};
const known = (table: Record<string, PlainKey>, key: string) =>
  Object.hasOwn(table, key) ? table[key] : undefined;

/** A task status as a label, or the raw value when it is not one Zack knows. */
export function statusLabel(status: string, language: Language) {
  const key = known(statusName, status);
  return key ? t(language, key) : status;
}

/** Zack's own labels of Slack's task buttons, each with the task's number. */
const numbered = {
  "suggestion.apply": "serverSlack.suggestionLabel",
  "task.status": "serverSlack.startedLabel",
  "task.approve": "serverSlack.completedLabel",
  "task.extend": "serverSlack.extendedLabel",
} as const;

/**
 * A stored action's label for a card in `language`: Zack's own, as its kind,
 * op and input show, is built again; what a person wrote is shown as stored.
 * `builtInDone`: the reply is a request's own "Erledigt", not a person's option.
 */
export function actionLabel(
  action: {
    kind: string;
    op: string;
    input: Record<string, unknown>;
    label: string;
    declineOp?: string | null;
  },
  language: Language,
  builtInDone = false,
) {
  const { kind, op, input, label } = action;
  if (kind === "propose" || kind === "confirm")
    return describeOp(op, input, language);
  // Slack's inbox buttons and the agent's suggestion cards carry Zack's
  // labels; an assignment's start button carries only the task's number.
  if (
    !["inbox", "suggestion"].includes(kind) ||
    action.declineOp === "task.decline"
  )
    return label;
  // A suggestion's input names the suggestion; its label keeps the number.
  const num = String(
    op === "suggestion.apply" ? /Z-(\d+)/.exec(label)?.[1] : input.id,
  );
  if (
    op === "task.approve" &&
    label === t("de", "serverSlack.acceptedLabel", { num })
  )
    return t(language, "serverSlack.acceptedLabel", { num });
  if (Object.hasOwn(numbered, op))
    return t(language, numbered[op as keyof typeof numbered], { num });
  if (op === "inbox.clear") return t(language, "serverSlack.read");
  if (op === "request.decide")
    return t(
      language,
      input.decision === "once"
        ? "serverSlack.allowOnce"
        : "serverSlack.decline",
    );
  if (op !== "task.answer" && op !== "request.answer") return label;
  const option = input.answer ?? input.reply;
  if (option === undefined) return t(language, "serverSlack.choiceSent");
  return t(language, "serverSlack.answerLabel", {
    option: builtInDone
      ? t(language, "serverSlack.actionDone")
      : String(option),
  });
}

/**
 * A decided action's failure in `language`. A task that moved on since the
 * button was shown is worded from its number; other results are kept.
 */
export function actionFailure(
  action: { result: string | null; meta: Record<string, unknown> | null },
  language: Language,
) {
  const num = (action.meta?.expect as { num?: unknown } | undefined)?.num;
  if (
    typeof num === "number" &&
    action.result === t("de", "serverSlack.changedMeanwhile", { num })
  )
    return t(language, "serverSlack.changedMeanwhile", { num });
  return action.result ?? t(language, "serverSlack.outcomeFailed");
}

export function describeOp(
  name: string,
  input: Record<string, unknown>,
  language: Language,
) {
  const id = ref(input.id);
  switch (name) {
    case "task.create":
      return t(language, "serverAgentLabels.taskCreate", {
        who: input.assignee ? "assignee" : "none",
        title: clip(input.title),
        assignee: input.assignee ? String(input.assignee) : "",
      });
    case "task.update":
      return t(language, "serverAgentLabels.taskUpdate", { id });
    case "task.status":
      return `${id} → ${statusLabel(String(input.status), language)}`;
    case "task.claim":
      return t(language, "serverAgentLabels.taskClaim", { id });
    case "task.assign":
      return input.assignee
        ? t(language, "serverAgentLabels.taskAssign", {
            id,
            assignee: String(input.assignee),
          })
        : t(language, "serverAgentLabels.taskUnassign", { id });
    case "task.decline":
      return t(language, "serverAgentLabels.taskDecline", { id });
    case "task.block":
      return t(language, "serverAgentLabels.taskBlock", {
        id,
        text: clip(input.text, 40),
      });
    case "task.unblock":
      return t(language, "serverAgentLabels.taskUnblock", { id });
    case "task.answer":
      return t(language, "serverAgentLabels.taskAnswer", {
        id,
        answer: clip(input.answer, 40),
      });
    case "task.approve":
      return t(language, "serverAgentLabels.taskApprove", { id });
    case "task.reject":
      return t(language, "serverAgentLabels.taskReject", { id });
    case "task.extend":
      return t(language, "serverAgentLabels.taskExtend", { id });
    case "todo.plan":
      return input.on
        ? t(language, "serverAgentLabels.todoPlan", {
            id,
            on: String(input.on),
          })
        : t(language, "serverAgentLabels.todoUnplan", { id });
    case "task.restore":
      return t(language, "serverAgentLabels.taskRestore", { id });
    case "task.link":
      return t(language, "serverAgentLabels.taskLink", {
        id,
        to: ref(input.to),
      });
    case "task.unlink":
      return t(language, "serverAgentLabels.taskUnlink", {
        id,
        to: ref(input.to),
      });
    case "comment.add":
      return t(language, "serverAgentLabels.commentAdd", {
        id,
        text: clip(input.text, 40),
      });
    case "suggestion.apply":
      return t(language, "serverAgentLabels.suggestionApply");
    case "suggestion.dismiss":
      return t(language, "serverAgentLabels.suggestionDismiss");
    case "inbox.clear":
      return t(language, "serverAgentLabels.inboxClear");
    case "project.status":
      return t(language, "serverAgentLabels.projectStatus", {
        project: String(input.slug ?? input.project ?? ""),
      }).trim();
    case "timeline.add":
      return t(language, "serverAgentLabels.timelineAdd", {
        title: clip(input.title),
      });
    case "history.revert":
      return t(language, "serverAgentLabels.historyRevert");
    case "doc.create":
    case "doc.update":
    case "doc.edit":
      return t(language, "serverAgentLabels.docWrite", {
        page: String(input.slug ?? clip(input.title)),
      });
    case "doc.archive":
      return t(language, "serverAgentLabels.docArchive", {
        page: String(input.slug ?? ""),
      }).trim();
    case "project.archive":
      return t(language, "serverAgentLabels.projectArchive", {
        project: String(input.slug ?? ""),
      }).trim();
    case "project.restore":
      return t(language, "serverAgentLabels.projectRestore", {
        project: String(input.slug ?? ""),
      }).trim();
  }
  const read = known(reading, name);
  if (read) {
    const detail =
      name === "search"
        ? clip(input.query, 40)
        : name === "task.get"
          ? id
          : name === "task.list" && input.assignee
            ? `@${input.assignee}`
            : name === "task.list" && input.project
              ? String(input.project)
              : "";
    return detail ? `${t(language, read)}: ${detail}` : t(language, read);
  }
  return name;
}

const fieldName: Record<string, PlainKey> = {
  title: "serverSlack.fieldTitle",
  body: "serverSlack.fieldBody",
  bodyMd: "serverSlack.fieldContent",
  text: "serverSlack.fieldText",
  note: "serverAgentLabels.fieldNote",
  answer: "serverSlack.fieldAnswer",
  reason: "serverSlack.fieldReason",
  assignee: "serverAgentLabels.fieldAssignee",
  status: "serverAgentLabels.fieldStatus",
  priority: "serverAgentLabels.fieldPriority",
  weight: "serverAgentLabels.fieldWeight",
  dueOn: "serverAgentLabels.fieldDue",
  on: "serverAgentLabels.fieldOn",
  project: "serverSlack.fieldProject",
  side: "serverAgentLabels.fieldSide",
  tags: "serverAgentLabels.fieldTags",
  options: "serverAgentLabels.fieldOptions",
  to: "serverAgentLabels.fieldTo",
  kind: "serverAgentLabels.fieldKind",
  level: "serverAgentLabels.fieldLevel",
  at: "serverAgentLabels.fieldAt",
  slug: "serverAgentLabels.fieldPage",
  parent: "serverAgentLabels.fieldParent",
  focus: "serverAgentLabels.fieldFocus",
  tier: "serverAgentLabels.fieldTier",
  statusText: "serverAgentLabels.fieldStand",
  name: "serverAgentLabels.fieldName",
  find: "serverSlack.fieldFind",
  replace: "serverSlack.fieldReplace",
};

/**
 * The stored target and every value a click would write, one line each, so a
 * person approves what will actually run. `full`: some value is shortened or
 * its line breaks and spacing are not shown; approval then goes through the
 * view of the complete stored input. `large`: even that view cannot hold it;
 * the card links to `target` in Zack and offers no approval in Slack.
 */
export function describeChanges(
  name: string,
  input: Record<string, unknown>,
  language: Language,
) {
  const lines: string[] = [];
  let full = false;
  // The complete view: a heading, then per value a label and 2,900-character parts.
  let viewBlocks = 1;
  for (const value of Object.values(input)) {
    if (value === undefined) continue;
    const text =
      typeof value === "string" ? value : JSON.stringify(value, null, 2);
    viewBlocks += 1 + Math.max(1, Math.ceil(Array.from(text).length / 2_900));
  }
  const large = viewBlocks > 99;
  const target =
    name.startsWith("task.") && input.id !== undefined
      ? `task:${String(input.id).replace(/^z-/i, "")}`
      : name.startsWith("doc.") && typeof input.slug === "string"
        ? `doc:${input.slug}`
        : undefined;
  if (input.id !== undefined && name !== "history.revert")
    lines.push(
      t(language, "serverAgentLabels.target", { target: ref(input.id) }),
    );
  for (const [key, value] of Object.entries(input)) {
    if (key === "id" || value === undefined) continue;
    const field = known(fieldName, key);
    const label = field ? t(language, field) : key;
    const raw =
      value === null
        ? t(language, "serverAgentLabels.empty")
        : key === "status"
          ? statusLabel(String(value), language)
          : key === "to"
            ? ref(value)
            : typeof value === "string"
              ? value
              : JSON.stringify(value);
    const shown = clip(raw, 160);
    if (shown !== raw) full = true;
    lines.push(`${label}: ${shown}`);
  }
  return {
    detail: lines.join("\n"),
    ...(full || large ? { full: true } : {}),
    ...(large ? { large: true } : {}),
    ...(target ? { target } : {}),
  };
}
