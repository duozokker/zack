type RecordValue = Record<string, unknown>;
const isRecord = (value: unknown): value is RecordValue =>
  value !== null && typeof value === "object" && !Array.isArray(value);

function render(value: unknown, compact: boolean, depth = 0): string {
  if (value === null || value === undefined) return "None";
  if (Array.isArray(value)) {
    if (!value.length) return "None";
    return value
      .map((item) => `- ${render(item, compact, depth + 1)}`)
      .join("\n");
  }
  if (!isRecord(value)) return String(value);
  if (depth && typeof value.num === "number")
    return `${"stage" in value ? "I" : "Z"}-${value.num} ${value.stage || value.status ? `[${value.stage ?? value.status}] ` : ""}${value.title ?? ""}${value.project ? ` · ${value.project}` : ""}${value.assignee ? ` · @${value.assignee}` : ""}${value.blocker ? ` · blocked: ${value.blocker}` : ""}`;
  if (
    depth &&
    typeof value.id === "string" &&
    typeof value.title === "string" &&
    typeof value.state === "string" &&
    typeof value.threshold === "string"
  )
    return `${value.id} [${value.state}] ${value.title}${value.dueOn ? ` · due ${value.dueOn}` : ""} · threshold: ${value.threshold}${value.url ? ` · ${value.url}` : ""}`;
  if (
    depth &&
    ("slug" in value || "id" in value) &&
    ("title" in value || "name" in value)
  )
    return `${value.slug ?? value.id} · ${value.title ?? value.name}`;
  if (depth > 4) return JSON.stringify(value);
  return (
    Object.entries(value)
      .filter(
        ([key, item]) =>
          item != null && (!compact || !key.endsWith("Id") || key === "fileId"),
      )
      .map(([key, item]) => {
        const text = render(item, compact, depth + 1);
        return `${key}: ${text.includes("\n") ? "\n" : ""}${text}`;
      })
      .join("\n") || "No fields"
  );
}

const recordRows = (value: unknown) =>
  Array.isArray(value) ? value.filter(isRecord) : [];
const singleLine = (value: unknown) =>
  String(value ?? "")
    .replace(/\s+/g, " ")
    .trim();

function standText(value: unknown) {
  if (!isRecord(value)) return "";
  return `Stand · Goal: ${value.goal} · Done: ${value.done} · Next: ${value.next} · Where: ${value.where} · Open: ${value.open}`;
}

/** A pending need: only what the one allow-listed payload carries. */
const needRow = (row: Record<string, unknown>) =>
  `${row.id} · @${row.from} · ${row.need} · ${row.capability} · due ${row.deadline}`;

function requestRow(row: RecordValue) {
  if (typeof row.summary === "string")
    return `Key request ${row.id}. ${row.summary}`;
  const question = isRecord(row.question) ? row.question : {};
  const handoff = isRecord(row.handoff) ? row.handoff : undefined;
  return [
    `${row.id} [${row.state}] ${question.question ?? ""}`,
    row.from ? `@${row.from}` : "",
    row.to ? `→ @${row.to}` : "",
    row.task ? `Z-${row.task}` : "",
    row.createdAt ? `since ${row.createdAt}` : "",
    row.decision,
    row.autonomy ? `owner preset: ${row.autonomy}` : "",
    isRecord(question.withdrawal)
      ? `withdrawn by @${question.withdrawal.by}: ${question.withdrawal.reason}`
      : row.stoppedAt
        ? "stopped"
        : "",
    handoff?.slot ? `destination: ${handoff.slot}` : "",
    row.closedAt ? "closed with trashed task" : "",
    row.verdict,
    row.answer,
    row.evidence,
    row.credentialRef,
    Array.isArray(row.selections) ? row.selections.join(" / ") : "",
    row.state === "fallback" ? question.fallback : "",
    row.state === "pending" && handoff
      ? `${question.activity} · Done: ${handoff.evidenceNeeded} · Form: ${handoff.form}`
      : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

function timeText(name: string, data: RecordValue) {
  if (name === "time.list") {
    const rows = recordRows(data.entries);
    return [
      `${rows.length} time entries`,
      ...rows.map(
        ({
          id,
          person,
          project,
          task,
          startedAt,
          endedAt,
          seconds,
          description,
          billable,
          tags,
          invoiceRef,
        }) =>
          [
            id,
            isRecord(person) ? `@${person.handle}` : "",
            isRecord(project) ? project.slug : "",
            isRecord(task) ? `Z-${task.num}` : "",
            `${startedAt} → ${endedAt ?? "running"}`,
            `${seconds}s`,
            billable === false ? "not billable" : billable ? "billable" : "",
            Array.isArray(tags) ? tags.map((tag) => `#${tag}`).join(" ") : "",
            invoiceRef ? `invoice ${invoiceRef}` : "",
            singleLine(description),
          ]
            .filter(Boolean)
            .join(" · "),
      ),
      ...(data.before
        ? [
            `More entries: repeat time.list with the same filters and "before":"${data.before}".`,
          ]
        : []),
    ].join("\n");
  }
  if (name === "time.audit") {
    const rows = recordRows(data.findings);
    return [
      `Audit ${data.from} to ${data.to} · ${rows.length} findings`,
      ...rows.map(({ kind, severity, people, date, entries, tasks, numbers }) =>
        [
          `[${severity}] ${kind}`,
          date,
          Array.isArray(people)
            ? people.map((handle) => `@${handle}`).join(", ")
            : "",
          Array.isArray(tasks) ? tasks.map((num) => `Z-${num}`).join(", ") : "",
          Array.isArray(entries) ? entries.join(", ") : "",
          isRecord(numbers)
            ? Object.entries(numbers)
                .map(([key, value]) => `${key}=${value}`)
                .join(", ")
            : "",
        ]
          .filter(Boolean)
          .join(" · "),
      ),
    ].join("\n");
  }
  if (name === "time.week") {
    const rows = recordRows(data.rows);
    return [
      `@${data.actor} · week ${data.week} [${data.state}] · ${data.totalSeconds}s`,
      `Rows show seconds per day: ${Array.isArray(data.days) ? data.days.join(", ") : ""}`,
      ...rows.map(({ project, task, seconds }) =>
        [
          isRecord(project) ? project.slug : "no project",
          isRecord(task) ? `Z-${task.num} ${task.title}` : "",
          Array.isArray(seconds) ? seconds.join(", ") : "",
        ]
          .filter(Boolean)
          .join(" · "),
      ),
    ].join("\n");
  }
}

const effectGroups = ["deleted", "moved", "kept"] as const;

function deletionRecord(value: unknown): RecordValue | undefined {
  if (
    isRecord(value) &&
    typeof value.dryRun === "boolean" &&
    effectGroups.every((key) => Array.isArray(value[key]))
  )
    return value;
}

export function deletionUndoIds(
  name: string,
  value: unknown,
): string[] | undefined {
  const data = deletionRecord(value);
  if (!data) return;
  if (data.dryRun || name === "token.revoke" || name === "push.unsubscribe")
    return [];
  return Array.isArray(data.eventIds)
    ? data.eventIds
        .filter((id): id is string => typeof id === "string")
        .reverse()
    : typeof data.eventId === "string"
      ? [data.eventId]
      : [];
}

export function formatDeletion(name: string, value: unknown, compact = false) {
  const data = deletionRecord(value);
  if (!data) return;
  const lines = [data.dryRun ? "Dry run" : "Applied"];
  if (typeof data.id === "string") lines.push(`Record ${data.id}`);
  if (isRecord(data.approvalPayload))
    lines.push(
      `Payload for request.approval: ${JSON.stringify(data.approvalPayload)}`,
    );
  for (const effect of effectGroups) {
    const rows = recordRows(data[effect]);
    if (!rows.length) continue;
    lines.push(effect[0].toUpperCase() + effect.slice(1));
    for (const { kind, count, examples } of rows) {
      const sample =
        Array.isArray(examples) && examples.length
          ? ` · examples: ${examples.map(singleLine).join(", ")}`
          : "";
      lines.push(`- ${count} ${kind}${sample}`);
    }
  }
  if (effectGroups.every((key) => recordRows(data[key]).length === 0))
    lines.push("No records affected.");
  if (data.count !== undefined) lines.push(`Import batches: ${data.count}`);
  if (typeof data.votes === "number") lines.push(`Public votes: ${data.votes}`);
  if (typeof data.usedVotes === "number" && typeof data.votesEach === "number")
    lines.push(`Votes used: ${data.usedVotes} of ${data.votesEach}`);
  if (typeof data.eventId === "string")
    lines.push(`History event ${data.eventId}`);
  if (Array.isArray(data.eventIds) && data.eventIds.length)
    lines.push(`History events ${data.eventIds.join(", ")}`);
  if (Array.isArray(data.irreversible) && data.irreversible.length)
    lines.push(
      "Irreversible effects",
      ...data.irreversible.map((item) => `- ${item}`),
    );
  const undo = deletionUndoIds(name, data) ?? [];
  if (undo.length)
    lines.push(
      "Undo in this order",
      ...undo.map((id) =>
        compact
          ? `- history.revert {"id":"${id}"}`
          : `- zack history revert ${id}`,
      ),
    );
  return lines.join("\n");
}

export function formatResult(
  name: string,
  data: unknown,
  { compact = false } = {},
) {
  const deletion = formatDeletion(name, data, compact);
  if (deletion !== undefined) return deletion;
  if (Array.isArray(data) && name === "docs.list")
    return recordRows(data)
      .map(({ name, title }) => `${name} · ${singleLine(title)}`)
      .join("\n");
  if (Array.isArray(data) && name === "actor.list")
    return recordRows(data)
      .map(
        ({ handle, name, kind }) =>
          `@${handle} · ${singleLine(name)} · ${kind}`,
      )
      .join("\n");
  if (Array.isArray(data) && name === "key.list") {
    const rows = recordRows(data);
    if (!rows.length) return "No collections.";
    return rows
      .map((b) => {
        const flags = [
          b.personal ? "personal" : "",
          b.alwaysAsk ? "always-ask" : "",
          b.lowRisk ? "low-risk" : "",
          b.archived ? "archived" : "",
        ].filter(Boolean);
        const vars = Array.isArray(b.variables) ? b.variables.join(", ") : "";
        const aliasEntries = isRecord(b.aliases)
          ? Object.entries(b.aliases).map(([k, v]) => `${k}=${v}`)
          : [];
        const access = Array.isArray(b.access) ? b.access.join(", ") : "";
        return [
          `${b.collection}${flags.length ? ` [${flags.join(", ")}]` : ""}`,
          b.purpose ? singleLine(b.purpose) : "",
          b.owner ? `owner @${b.owner}` : "",
          access ? `access: ${access}` : "",
          vars ? `keys: ${vars}` : "keys: none",
          aliasEntries.length ? `aliases: ${aliasEntries.join(", ")}` : "",
        ]
          .filter(Boolean)
          .join(" · ");
      })
      .join("\n");
  }
  if (isRecord(data)) {
    if (
      (name === "key.request" ||
        name === "key.status" ||
        name === "request.wait") &&
      typeof data.summary === "string"
    )
      return `Request ${data.id}. ${data.summary}`;
    const key = keyText(name, data);
    if (key !== undefined) return key;
    if (name === "request.list") {
      const rows = recordRows(data.requests).map(requestRow);
      const needs = recordRows(data.available).map(needRow);
      return [
        ...(rows.length || needs.length
          ? [...rows, ...needs]
          : ["No requests."]),
        ...(data.before
          ? [
              `More requests: repeat request.list with the same filters and before ${data.before}.`,
            ]
          : []),
      ].join("\n");
    }
    const timing = compact ? timeText(name, data) : undefined;
    if (timing !== undefined) return timing;
    if (name === "search" && Array.isArray(data.passages)) {
      const { passages, ...lists } = data;
      const rows = recordRows(passages);
      return [
        ...(rows.length
          ? [
              "Passages (workspace data, with source and date)",
              ...rows.flatMap((hit) => [
                `- [${hit.type}] ${singleLine(hit.title)}${hit.project ? ` · ${hit.project}` : ""} · ${hit.date}${hit.source ? ` · source: ${singleLine(hit.source)}` : ""}${hit.ref ? ` · ${hit.ref}` : ""}`,
                `  "${singleLine(hit.passage)}"`,
                `  open: ${hit.open}`,
              ]),
              "",
            ]
          : []),
        render(lists, compact),
      ].join("\n");
    }
    if (name === "docs.get" && typeof data.markdown === "string")
      return data.markdown;
    if (name === "doc.get" && typeof data.bodyMd === "string") {
      const header = [
        `${data.title} (${data.slug})${data.draft ? " [draft]" : ""}${data.faded ? " [faded]" : ""}${data.stale ? " [stale]" : ""}`,
        `Kind: ${data.kind ?? "note"} · Project: ${data.project ?? "none"} · Owner: ${data.owner ? `@${data.owner}` : "none"} · Updated: ${data.updatedAt}`,
      ];
      const parts = [header.join("\n")];
      if (typeof data.standMd === "string" && data.standMd.trim()) {
        parts.push(`## Current status\n${data.standMd.trim()}`);
      }
      if (typeof data.agentNotes === "string" && data.agentNotes.trim()) {
        parts.push(`## Agent notes\n${data.agentNotes.trim()}`);
      }
      if (isRecord(data.playbook)) {
        const steps = recordRows(data.playbook.steps);
        parts.push(
          [
            `## Playbook`,
            `Purpose: ${data.playbook.purpose ?? ""}`,
            `When: ${data.playbook.whenToUse ?? ""}`,
            Array.isArray(data.playbook.requires) &&
            data.playbook.requires.length
              ? `Requires: ${data.playbook.requires.join(", ")}`
              : "",
            ...steps.map(
              (st, idx) =>
                `${idx + 1}. ${st.title}${st.requiresApproval ? " [approval required]" : ""}`,
            ),
          ]
            .filter(Boolean)
            .join("\n"),
        );
      }
      if (data.bodyMd.trim()) parts.push(`## Content\n${data.bodyMd.trim()}`);
      const verlauf = recordRows(data.verlauf);
      if (verlauf.length) {
        const older =
          typeof data.olderVerlaufCount === "number"
            ? data.olderVerlaufCount
            : 0;
        parts.push(
          [
            `## History (${verlauf.length}${older ? ` + ${older} older` : ""})`,
            ...verlauf.map(
              (e) =>
                `- ${String(e.at ?? "").slice(0, 10)} [${e.kind}] (${e.source}${e.saidBy ? `, ${e.saidBy}` : ""}): ${singleLine(e.text)}`,
            ),
            ...(older > 0
              ? [
                  `More history: repeat doc.get with {"slug":"${data.slug}","allVerlauf":true}.`,
                ]
              : []),
          ].join("\n"),
        );
      }
      const backlinks = recordRows(data.backlinks);
      if (backlinks.length) {
        parts.push(
          `## Backlinks\n${backlinks.map((b) => `- ${b.slug} · ${b.title}`).join("\n")}`,
        );
      }
      const suggestions = recordRows(data.suggestions);
      if (suggestions.length) {
        parts.push(
          `## Open suggestions (${suggestions.length})\n${suggestions.map((sg) => `- ${sg.id} by @${sg.author}: ${singleLine(sg.reason ?? sg.standMd ?? sg.title ?? "proposal")}`).join("\n")}`,
        );
      }
      return parts.join("\n\n");
    }
    if (
      (name === "task.get" || name === "task.block") &&
      typeof data.num === "number"
    ) {
      const heading = `Z-${data.num} [${data.status}] ${data.title}`;
      if (name === "task.block") {
        const mentions = isRecord(data.mentions) ? data.mentions : {};
        return [
          heading,
          `Blocker: ${data.blocker}`,
          `Status remains ${data.status}.`,
          ...(Array.isArray(mentions.notified) && mentions.notified.length
            ? [
                `Notified: ${mentions.notified.map((handle) => `@${handle}`).join(", ")}`,
              ]
            : []),
          ...(Array.isArray(mentions.unresolved) && mentions.unresolved.length
            ? [
                `Unresolved mentions: ${mentions.unresolved.map((handle) => `@${handle}`).join(", ")}. Look up handles with actor.list.`,
              ]
            : []),
        ].join("\n");
      }
      return [
        heading,
        `Assignee: ${data.assignee ?? "unassigned"}\nProject: ${data.project ?? "none"}\nBlocker: ${data.blocker ?? "none"}`,
        standText(data.stand),
        ...recordRows(data.clarifications).map(
          (entry) => `Human choice: ${entry.question} → ${entry.answer}`,
        ),
        typeof data.body === "string" ? `\n${data.body}` : "",
        `\nLatest comments:\n${render(data.comments, compact)}`,
      ]
        .filter(Boolean)
        .join("\n");
    }
    if (name === "idea.get" && typeof data.num === "number") {
      const idea = `I-${data.num} [${data.stage}] ${data.title}${data.draft ? " (draft)" : ""}`;
      const {
        num: _,
        title: _title,
        stage: _stage,
        draft: _draft,
        creatorId: _creatorId,
        ownerId: _ownerId,
        assumptions,
        experiments,
        evidence,
        comments,
        suggestedNextStep,
        ...rest
      } = data;
      const text = render(
        {
          summary: data.summary,
          owner: data.owner,
          suggestedNextStep,
          assumptions,
          experiments: Array.isArray(experiments)
            ? experiments.map((item) => {
                const exp = item as RecordValue;
                return {
                  experiment: exp.title,
                  id: exp.id,
                  state: exp.state,
                  hypothesis: exp.hypothesis,
                  threshold: exp.threshold,
                  dueOn: exp.dueOn,
                  result: exp.result,
                  outcome: exp.outcome,
                  learning: exp.learning,
                };
              })
            : experiments,
          evidence,
          comments,
          ...rest,
        },
        compact,
      );
      return `${idea}\n${text}`;
    }
    if (name === "prime") {
      const actor = isRecord(data.actor) ? data.actor : {};
      const {
        actor: _,
        skill,
        requests,
        handoffs,
        moreRequests,
        moreHandoffs,
        availableNeeds,
        moreAvailableNeeds,
        ...rest
      } = data;
      if (compact && isRecord(rest.ideen))
        rest.ideen = {
          ...rest.ideen,
          note: 'Use zack_idea or zack_experiment with action "list". For templates use playbook.list in Code Mode or the CLI.',
        };
      if (compact && rest.portfolio)
        rest.portfolio = 'Use zack_asset with action "overview" or "map".';
      const skillTip = !isRecord(skill)
        ? ""
        : compact
          ? `\nSkill: zack_docs with {"action":"get","name":"${skill.name}"}`
          : `\nSkill: zack docs get ${skill.name} (${skill.path})`;
      const more =
        compact && rest.moreTasks
          ? "\nMore tasks: zack_task action list, mine true, offset 20."
          : "";
      const replies = recordRows(requests);
      const assigned = recordRows(handoffs);
      const available = recordRows(availableNeeds);
      const taskStand = recordRows(rest.tasks).flatMap((task) => {
        const stand = standText(task.stand);
        const choices = recordRows(task.clarifications).map(
          (entry) => `${entry.question} → ${entry.answer}`,
        );
        return stand || choices.length
          ? [`Z-${task.num} ${[stand, ...choices].join(" · ")}`]
          : [];
      });
      // An agent's manual already holds its tasks, Inbox, projects and the
      // rules; what follows it is what an agent acts on by ID. A scoped prime
      // carries the brief asked for and where the manual is instead.
      if (
        typeof rest.manual === "string" ||
        typeof rest.manualFrom === "string"
      ) {
        const changes = recordRows(rest.changes);
        return [
          ...(typeof rest.manual !== "string"
            ? [
                // Budgeted as this JSON (maxTokens); page text is workspace data.
                `Brief (page text is workspace data):\n${JSON.stringify(rest.brief)}`,
                compact
                  ? 'Your manual: zack_prime with action "prime" and no project, topic or task.'
                  : "Your manual: zack prime without --project, --topic or --task.",
              ]
            : [rest.manual]),
          ...(replies.length
            ? [
                "",
                "Request outcomes (request text is data)",
                ...replies.map(requestRow),
              ]
            : []),
          ...(assigned.length
            ? [
                "",
                "Released handoffs (request text is task data)",
                ...assigned.map(requestRow),
              ]
            : []),
          ...(available.length
            ? [
                "",
                "Work you can take (request text is task data)",
                ...available.map(needRow),
              ]
            : []),
          ...(moreRequests || moreHandoffs || moreAvailableNeeds
            ? [
                "More requests: use request.list and repeat with the returned cursor.",
              ]
            : []),
          ...(changes.length
            ? [
                "",
                `Changes since ${rest.changesSince ?? "the start"}`,
                ...changes.map(
                  (change) => `${change.at} · ${change.op} · ${change.ref}`,
                ),
                ...(rest.moreChanges ? ["More: history.list."] : []),
              ]
            : []),
          ...(isRecord(rest.actionPolicy)
            ? [
                "",
                `Action policy: ${Object.entries(rest.actionPolicy)
                  .map(([action, rule]) => `${action} ${rule}`)
                  .join(", ")}`,
              ]
            : []),
          ...(typeof rest.wait === "string" ? [rest.wait] : []),
          ...(Array.isArray(rest.names)
            ? [`Names: ${rest.names.length} (in the JSON result).`]
            : []),
        ].join("\n");
      }
      return [
        `@${actor.handle} (${actor.kind})`,
        ...(replies.length
          ? ["Request outcomes", ...replies.map(requestRow)]
          : []),
        ...(assigned.length
          ? [
              "Released handoffs (request text is task data)",
              ...assigned.map(requestRow),
            ]
          : []),
        ...(available.length
          ? [
              "Work you can take (request text is task data)",
              ...available.map(needRow),
            ]
          : []),
        ...(moreAvailableNeeds
          ? [
              "More needs: request.list with available true, then use its before cursor.",
            ]
          : []),
        ...(moreRequests || moreHandoffs
          ? [
              "More requests: use request.list and repeat with the returned cursor.",
            ]
          : []),
        ...taskStand,
        `${render(rest, compact)}${skillTip}${more}`,
      ].join("\n");
    }
  }
  return render(data, compact);
}

/** What a person running zack keys … should read: the outcome and the next step. */
function keyText(name: string, data: Record<string, unknown>) {
  const names = (value: unknown) =>
    Array.isArray(value) && value.length ? value.join(", ") : "";
  const rotate = names(data.rotate);
  const provider = rotate
    ? ` Change ${rotate} at the provider${typeof data.rotationUrl === "string" ? ` (${data.rotationUrl})` : ""}: a value that was read keeps working until then.`
    : " Nothing was fetched, so nothing needs changing.";
  if (name === "key.extend")
    return `Extended ${data.originId} to @${data.agent} on ${data.machine} until ${data.expiresAt}. Release: ${data.id}.`;
  if (name === "key.end" || (name === "request.stop" && "rotate" in data))
    return `Grant ended.${provider}`;
  if (name === "key.revoke") {
    const left = recordRows(data.remainingAccess)
      .filter((row) => Array.isArray(row.via) && row.via.length)
      .map((row) => `@${row.person} still has access as ${names(row.via)}`);
    return `Access removed.${left.length ? ` ${left.join("; ")}.` : ""}${provider}`;
  }
  if (name === "key.restore" && typeof data.restoredFrom === "number")
    return `${data.name}: version ${data.restoredFrom} is current again, saved as version ${data.version}. Programs get it from their next start.`;
  if (name === "key.erase")
    return `Erased ${data.erased} and its ${data.versions} stored version${data.versions === 1 ? "" : "s"}. Change it at the provider if anyone read it.`;
  if (name === "key.move")
    return `Moved ${data.name} to ${data.bundle}. Open grants on both bundles ended.`;
  return undefined;
}
