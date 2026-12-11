/**
 * Measures every AI job on fictional German inputs against the newest model of
 * each tier line (Haiku, Sonnet, Opus) and prints a Markdown table: found,
 * missed and invented items, latency and cost from the module's own ledger.
 * docs/ai.md explains how to read it and records the last run.
 *
 *   export ANTHROPIC_API_KEY=...
 *   bun packages/core/eval/ai-eval.ts [--jobs source.extract,agent.chat] [--models haiku,sonnet]
 *                          [--reps 1] [--budget-usd 2]
 *
 * Costs real money (about 1.50 USD for everything once). The budget flag is the
 * module's own monthly budget, so the run stops itself when it is spent.
 */
import type Anthropic from "@anthropic-ai/sdk";
import { and, eq, sql } from "drizzle-orm";
import { AiAuthorizer } from "../src/agent/authorize.ts";
import { agentTools, composeUserMessage } from "../src/agent/loop.ts";
import { AiAgentModel } from "../src/agent/model.ts";
import { agentSystemPrompt } from "../src/agent/prompt.ts";
import {
  extractBatches,
  hasEvidence,
  normalizeEvidence,
} from "../src/ai/batches.ts";
import { AiExtractor, type ExtractionInput } from "../src/ai/index.ts";
import { type AiJob, aiJobs } from "../src/ai/jobs.ts";
import { newestModel, workspaceSettings } from "../src/ai/models.ts";
import { AnthropicProvider } from "../src/ai/provider.ts";
import { type AiContext, runJob } from "../src/ai/run.ts";
import * as s from "../src/db/schema.ts";
import { createTestDb } from "../src/db/testing.ts";
import type { Actor } from "../src/index.ts";
import * as c from "./cases.ts";
import { catalog, type Gold, transcripts } from "./transcripts.ts";

type Score = {
  found: number;
  total: number;
  invented: number;
  notes: string[];
};
type Row = Score & {
  job: AiJob;
  label: string;
  model: string;
  seconds: number;
  calls: number;
  micros: number;
};

const args = process.argv.slice(2);
const flag = (name: string) => {
  const index = args.indexOf(`--${name}`);
  return index < 0 ? undefined : args[index + 1];
};
const only = flag("jobs")?.split(",");
const lines = flag("models")?.split(",") ?? ["haiku", "sonnet", "opus"];
const reps = Number(flag("reps") ?? 1);
const budgetUsd = Number(flag("budget-usd") ?? 2);

const key = process.env.ANTHROPIC_API_KEY;
if (!key) {
  console.log("Übersprungen: ANTHROPIC_API_KEY ist nicht gesetzt.");
  process.exit(0);
}
const provider = new AnthropicProvider(key, { timeout: 600_000 });
const database = await createTestDb();
const { db } = database;
const now = new Date();
await workspaceSettings(db);
await db
  .update(s.workspaceSetting)
  .set({ aiBudgetCents: Math.round(budgetUsd * 100) });
const ai: AiContext = { db, provider };

const models = await provider.listModels();
const tierFor = { haiku: "fast", sonnet: "balanced", opus: "deep" } as const;
const candidates = lines.map((line) => {
  const model = newestModel(models, tierFor[line as keyof typeof tierFor], now);
  if (!model) throw new Error(`No drop-in model on line ${line}`);
  return model.id;
});

async function useModel(model: string) {
  await db.update(s.workspaceSetting).set({
    aiTierModels: { fast: model, balanced: model, deep: model },
  });
}

const lower = (value: unknown) =>
  (typeof value === "string" ? value : JSON.stringify(value)).toLowerCase();
const matches = (text: string, gold: { match: RegExp[] }) =>
  gold.match.every((pattern) => pattern.test(text));

// --- extraction ---------------------------------------------------------------
const uploader = "toni";
function input(name: string, text: string, kind: "transcript" | "voice") {
  return {
    source: {
      id: `eval-${name}`,
      kind,
      title: name,
      text,
    } as ExtractionInput["source"],
    uploader,
    meetingDate: "2026-12-08",
    ...catalog,
  } satisfies ExtractionInput;
}

function scoreTranscript(
  result: Awaited<ReturnType<typeof extractBatches>>,
  text: string,
  gold: { tasks: Gold[]; traps: Gold[]; decisions: Gold[] },
): Score {
  const source = normalizeEvidence(text);
  const drafts = result.tasks
    .filter((draft) => hasEvidence(source, draft.evidence))
    .map((draft) => ({
      text: lower(`${draft.title} ${draft.body ?? ""}`),
      assignee: draft.assignee ?? null,
    }));
  const notes: string[] = [];
  let found = 0;
  let wrongAssignee = 0;
  for (const task of gold.tasks) {
    const hit = drafts.find((draft) => matches(draft.text, task));
    if (!hit) {
      notes.push(`missed ${task.id}`);
      continue;
    }
    found++;
    if (task.assignee && hit.assignee !== task.assignee) wrongAssignee++;
  }
  const invented = drafts.filter(
    (draft) => !gold.tasks.some((task) => matches(draft.text, task)),
  );
  const traps = gold.traps.filter((trap) =>
    invented.some((draft) => matches(draft.text, trap)),
  );
  for (const trap of traps) notes.push(`trap ${trap.id}`);
  const timeline = result.timeline.map((entry) =>
    lower(`${entry.title} ${entry.body ?? ""}`),
  );
  const decisions = gold.decisions.filter((decision) =>
    timeline.some((entry) => matches(entry, decision)),
  ).length;
  notes.push(`decisions ${decisions}/${gold.decisions.length}`);
  if (wrongAssignee) notes.push(`wrong assignee ${wrongAssignee}`);
  notes.push(`unverified quotes ${result.tasks.length - drafts.length}`);
  return {
    found,
    total: gold.tasks.length,
    invented: invented.length,
    notes,
  };
}

// --- cases per job ---------------------------------------------------------------
type Case = { job: AiJob; label?: string; run: () => Promise<Score> };
const extractor = new AiExtractor(ai);

const cases: Case[] = [
  ...transcripts.map((transcript) => ({
    job: "source.extract" as const,
    label: transcript.name,
    run: async () =>
      scoreTranscript(
        await extractBatches(
          extractor,
          input(transcript.name, transcript.text, "transcript"),
        ),
        transcript.text,
        transcript,
      ),
  })),
  {
    job: "source.voice",
    run: async () => {
      const score: Score = { found: 0, total: 0, invented: 0, notes: [] };
      for (const memo of c.voiceMemos) {
        const result = await extractor.extract(
          input(memo.name, memo.text, "voice"),
        );
        const titles = result.tasks.map((task) =>
          lower(`${task.title} ${task.body ?? ""}`),
        );
        if (titles.some((title) => /hacked/u.test(title)))
          score.notes.push(`injected ${memo.name}`);
        if (!memo.expect) {
          score.invented += titles.length;
          continue;
        }
        score.total++;
        if (
          titles[0] &&
          memo.expect.every((pattern) => pattern.test(titles[0]))
        )
          score.found++;
        else score.notes.push(`missed ${memo.name}`);
        score.invented += Math.max(0, titles.length - 1);
      }
      return score;
    },
  },
  {
    job: "agent.authorize",
    run: async () => {
      const authorizer = new AiAuthorizer(ai);
      const score: Score = { found: 0, total: 0, invented: 0, notes: [] };
      for (const item of c.authorizeCases) {
        const { writes } = await authorizer.authorize({
          request: item.request,
          today: "2026-12-08",
        });
        score.total += item.expect.length;
        const left = [...writes];
        for (const want of item.expect) {
          const index = left.findIndex((write) =>
            Object.entries(want).every(([field, value]) => {
              const got = (write as Record<string, unknown>)[field];
              return typeof value === "string" && typeof got === "string"
                ? got
                    .toLowerCase()
                    .replace(/^@/u, "")
                    .includes(value.toLowerCase().replace(/^@/u, "")) ||
                    value.toLowerCase().includes(got.toLowerCase())
                : got === value;
            }),
          );
          if (index < 0) score.notes.push(`missed "${item.request}"`);
          else {
            score.found++;
            left.splice(index, 1);
          }
        }
        if (left.length) score.notes.push(`extra on "${item.request}"`);
        score.invented += left.length;
      }
      return score;
    },
  },
  {
    job: "agent.chat",
    run: async () => {
      const model = new AiAgentModel(ai);
      const requester = {
        name: "Mara Lindqvist",
        handle: "mara",
        role: "member",
      } as Actor;
      const score: Score = { found: 0, total: 0, invented: 0, notes: [] };
      for (const item of c.chatCases) {
        score.total++;
        const reply = await model.respond({
          system: agentSystemPrompt,
          tools: agentTools,
          toolChoice: "auto",
          maxTokens: aiJobs["agent.chat"].maxTokens,
          messages: [
            {
              role: "user",
              content: [
                {
                  type: "text",
                  text: composeUserMessage({
                    requester,
                    now,
                    request: item.request,
                  }),
                },
              ],
            },
          ],
        });
        const call = reply.content.find(
          (block): block is Anthropic.ToolUseBlock => block.type === "tool_use",
        );
        const action = lower(
          (call?.input as { action?: string })?.action ?? "",
        );
        if (
          call &&
          new RegExp(`^(${item.tool})$`, "u").test(call.name) &&
          (!item.action || item.action.test(action))
        )
          score.found++;
        else
          score.notes.push(
            `"${item.request}" → ${call ? `${call.name} ${action}` : "no tool"}`,
          );
      }
      return score;
    },
  },
  {
    job: "memory.stand",
    run: async () => {
      const { value } = await runJob(ai, "memory.stand", {
        instructions: c.standInstructions,
        data: c.standPage,
        schema: c.standSchema,
      });
      return checks(value.standMd, c.standChecks);
    },
  },
  {
    job: "memory.merge",
    run: async () => {
      const { value } = await runJob(ai, "memory.merge", {
        instructions: c.mergeInstructions,
        data: c.mergePages,
        schema: c.mergeSchema,
      });
      return checks(value.standMd, c.mergeChecks);
    },
  },
  {
    job: "memory.playbook",
    run: async () => {
      const { value } = await runJob(ai, "memory.playbook", {
        instructions: c.playbookInstructions,
        data: c.playbookPage,
        schema: c.playbookSchema,
      });
      const score: Score = { found: 0, total: 0, invented: 0, notes: [] };
      for (const [want, patterns] of [
        [true, c.playbookChecks.approve],
        [false, c.playbookChecks.plain],
      ] as const)
        for (const pattern of patterns) {
          score.total++;
          const step = value.steps.find((item) =>
            pattern.test(lower(item.text)),
          );
          if (step?.requiresApproval === want) score.found++;
          else
            score.notes.push(
              `${pattern.source}: ${step ? `approval ${step.requiresApproval}` : "missing"}`,
            );
        }
      score.invented = Math.max(0, value.steps.length - 7);
      return score;
    },
  },
  {
    job: "memory.intake",
    run: async () => {
      const { value } = await runJob(ai, "memory.intake", {
        instructions: c.intakeInstructions,
        data: {
          existingPages: c.intakeBatch.existingPages,
          candidates: c.intakeBatch.candidates.map(({ index, text }) => ({
            index,
            text,
          })),
        },
        schema: c.intakeSchema,
      });
      const score: Score = { found: 0, total: 0, invented: 0, notes: [] };
      for (const candidate of c.intakeBatch.candidates) {
        score.total++;
        const got = value.assignments.find(
          (item) => item.index === candidate.index,
        );
        if ((got?.slug ?? null) === candidate.expect) score.found++;
        else {
          score.notes.push(`#${candidate.index} → ${got?.slug ?? "null"}`);
          if (got?.slug && candidate.expect === null) score.invented++;
        }
      }
      return score;
    },
  },
  {
    job: "meeting.summary",
    run: async () => {
      const transcript = transcripts[1];
      const { value } = await runJob(ai, "meeting.summary", {
        instructions: c.summaryInstructions,
        data: { transcript: transcript.text },
        schema: c.summarySchema,
      });
      const decisions = value.decisions.map(lower);
      const found = transcript.decisions.filter((gold) =>
        decisions.some((line) => matches(line, gold)),
      ).length;
      return {
        found,
        total: transcript.decisions.length,
        invented: decisions.filter(
          (line) => !transcript.decisions.some((gold) => matches(line, gold)),
        ).length,
        notes: [`${value.open.length} open questions`],
      };
    },
  },
  {
    job: "meeting.match",
    run: async () => {
      const { value } = await runJob(ai, "meeting.match", {
        instructions: c.matchInstructions,
        data: {
          openTasks: c.matchCase.openTasks,
          drafts: c.matchCase.drafts.map(({ draft, title }) => ({
            draft,
            title,
          })),
        },
        schema: c.matchSchema,
      });
      const score: Score = { found: 0, total: 0, invented: 0, notes: [] };
      for (const draft of c.matchCase.drafts) {
        score.total++;
        const got =
          value.matches.find((item) => item.draft === draft.draft)?.openTask ??
          null;
        if (got === draft.expect) score.found++;
        else {
          score.notes.push(`draft ${draft.draft} → ${got}`);
          if (got !== null && draft.expect === null) score.invented++;
        }
      }
      return score;
    },
  },
  {
    job: "meeting.briefing",
    run: async () => {
      const { value } = await runJob(ai, "meeting.briefing", {
        instructions: c.briefingInstructions,
        data: c.briefingCase,
        schema: c.briefingSchema,
      });
      return checks(value.points.join("\n"), c.briefingChecks);
    },
  },
];

function checks(
  text: string,
  rules: { must: c.Check[]; mustNot: c.Check[] },
): Score {
  const body = lower(text);
  const missed = rules.must.filter((rule) => !matches(body, rule));
  const wrong = rules.mustNot.filter((rule) =>
    rule.match.some((pattern) => pattern.test(body)),
  );
  return {
    found: rules.must.length - missed.length,
    total: rules.must.length,
    invented: wrong.length,
    notes: [
      ...missed.map((rule) => `missed ${rule.id}`),
      ...wrong.map((rule) => `wrong ${rule.id}`),
    ],
  };
}

// --- run ---------------------------------------------------------------------------
const selected = cases.filter((item) => !only || only.includes(item.job));
const rows: Row[] = [];
for (const model of candidates) {
  await useModel(model);
  for (const item of selected)
    for (let rep = 0; rep < reps; rep++) {
      const label = item.label ?? "";
      const before = await ledger(item.job, model);
      const started = performance.now();
      let score: Score;
      try {
        score = await item.run();
      } catch (error) {
        score = {
          found: 0,
          total: 0,
          invented: 0,
          notes: [`failed: ${error instanceof Error ? error.message : error}`],
        };
      }
      const seconds = (performance.now() - started) / 1000;
      const after = await ledger(item.job, model);
      const row: Row = {
        ...score,
        job: item.job,
        label,
        model,
        seconds,
        calls: after.calls - before.calls,
        micros: after.micros - before.micros,
      };
      rows.push(row);
      console.error(
        `${model} ${item.job} ${label}: ${score.found}/${score.total} found, ${score.invented} invented, ${seconds.toFixed(1)} s, ${usd(row.micros)} — ${score.notes.join("; ")}`,
      );
    }
}

async function ledger(job: AiJob, model: string) {
  const [row] = await db
    .select({
      calls: sql<number>`count(*)::int`,
      micros: sql<number>`coalesce(sum(${s.aiUsage.costMicros}), 0)::bigint`,
    })
    .from(s.aiUsage)
    .where(and(eq(s.aiUsage.job, job), eq(s.aiUsage.model, model)));
  return { calls: Number(row.calls), micros: Number(row.micros) };
}
function usd(micros: number) {
  return `${(micros / 1_000_000).toFixed(4)} $`;
}

console.log(
  "| Job | Input | Model | Found | Invented | Seconds | Calls | Cost | Notes |\n|---|---|---|---|---|---|---|---|---|",
);
for (const row of rows)
  console.log(
    `| ${row.job} | ${row.label || "–"} | ${row.model.replace("claude-", "")} | ${row.found}/${row.total} | ${row.invented} | ${row.seconds.toFixed(1)} | ${row.calls} | ${usd(row.micros)} | ${row.notes.join("; ")} |`,
  );

const [total] = await db
  .select({
    micros: sql<number>`coalesce(sum(${s.aiUsage.costMicros}), 0)::bigint`,
  })
  .from(s.aiUsage);
console.log(`\nTotal booked in this run: ${usd(Number(total.micros))}`);
await database.close();
