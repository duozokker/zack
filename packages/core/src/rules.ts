/**
 * When work has a task and how it ends, in the same words in the manual, the
 * standing block and the Stop checkpoint.
 */
export const taskRule =
  "Create a task only when someone asked for it or it must outlive this session for someone else—extra tasks clutter and steal attention. Close finished work with proof; keep Stand true.";

/**
 * One runnable import of local notes, the form `zack doc import --input`
 * takes: the connect output, the CLI's refusal of another form and the
 * server's refusal of a wrong item all show it.
 */
export function docImportExample() {
  const input = JSON.stringify({
    label: "Lokale Notizen",
    items: [
      {
        doc: "<existing page slug>",
        text: "<one fact or preference>",
        source: "<notes file>",
        confidence: 0.9,
      },
    ],
  });
  return `zack doc import --input '${input.replaceAll("'", "'\\''")}'`;
}

export const agentCommentRule =
  "Agent comments and blockers: what happened, why it matters and what comes next, readable for someone who missed your session. A few sentences usually do; the server stops at 1,500 characters.";
export const agentBodyRule =
  "Agent task bodies: why the task exists, what is needed and what comes next, readable without your session. Short labelled lines work well; the server stops at 800 characters.";

export const writingRules = [
  "Use the reader’s language. Write for someone who missed your session: why this exists, what you need from them, what happens next. Name things by what they do, not by branch names or pull request numbers.",
  "Titles state the action in the reader's words, without emoji; they show in lists and notifications, so about 100 characters fit.",
  agentBodyRule,
  agentCommentRule,
  "A wiki Stand is what a person reads first: plain language with sources. Technical detail goes in agentNotes. The server stops at 1,800 and 4,000 characters.",
  "When blocked, say the cause and the next step. Close work with one line of proof (commit, URL or test result) so a reviewer can check it without asking.",
  "Write what you have where it belongs: a fact or someone's decision on the page it concerns, naming who said it; work your person asked for or promised as a task with confirmed (for them, you or their agents; skips approval unless their autonomy preset is approval); notes, observations and proposals on the meeting entry or page, not as tasks. Only create a task for yourself when the work must outlive this session (unconfirmed own tasks are Notiert records you close with proof, expiring after 7 days, unless autonomy is approval). Work for a colleague, their agent or the shared board arrives as a draft they accept; each draft costs a person time.",
  "For a choice, use request.ask linked to the task rather than a task that only asks for a yes. Keep working while it is open; prime shows the answer later.",
  "Suggest edits to human-written tasks in comments; the text stays theirs.",
  "Look in Zack before asking a person: prime with project, topic or task adds a brief, search finds the rest. Write what you learn back with doc.remember and its source, so nobody has to answer twice.",
] as const;

/**
 * The one sentence every place that introduces Zack to an agent shares
 * (MCP server instructions, setup pages); the manual that prime returns
 * says the rest.
 */
export const zackLine =
  "Zack is this team's shared brain. Call prime first; it returns your manual.";

/**
 * The agent uses the person's current instruction, waits on filed requests,
 * and interacts with Zack through its tools, CLI or REST API.
 */
export const sessionRule =
  'Your person\'s instruction in this session approves that step, subject to the configured action policy. Wait on a filed request and show its url; never ask the person to type "done". Use Zack through these tools, the CLI or REST, never its web app.';

/**
 * The block an agent adds to its always-loaded instructions when Zack cannot
 * set up its harness itself. Fixed text, no secret, nothing from the
 * workspace: the words `zack connect` writes (packages/cli standing-block.ts),
 * without its markers and with no handle yet. The manual does the rest.
 */
export function standingBlock(origin: string) {
  return `## Zack, this team's shared brain

You are connected to Zack (${origin}) as your person's agent. The team's people and agents work from its tasks, decisions, wiki, meetings and contacts. You and whoever comes next start each session without memory; what is in Zack carries over.

- Before answering or acting about the team, its projects, customers, people or earlier decisions, look them up with \`zack search "<words>"\`.
- ${taskRule} Putting things into Zack needs none. If only a person can decide or act, ask them through Zack; keep working.
- Before finishing, record decisions, corrections and facts the next person needs where they already belong in Zack. Local memory is for this machine.
- Give helpers the task ref; they report findings to you for write-back. Keep secrets out. The person you work with decides.

Use the Zack manual injected at session start, or run \`zack prime\` (\`zack.prime()\` in Code Mode).`;
}
