/**
 * English demo dataset for `scripts/seed-demo.ts --lang en`.
 * Uses the same fictional cast as the German seed:
 * Toni Hartwig (@toni), Jonas Weber (@jonas), Mara Lindqvist (@mara), Lea Sommer (@lea)
 * with agents claude-toni, codex-jonas, ops-mara and projects Farnquadrat, Glutbogen, Tonregal, Flockentakt.
 */
import { SQL } from "bun";

export type SeedClient = { headers: Record<string, string> };

export type SeedHelpers = {
  op: (
    client: SeedClient,
    name: string,
    input?: Record<string, unknown>,
    // biome-ignore lint/suspicious/noExplicitAny: loosely typed seed API response
  ) => Promise<any>;
  exists: <T>(run: Promise<T>) => Promise<T | null>;
  day: (offset: number) => string;
  monthsAgo: (months: number, dayOfMonth: number) => string;
  toni: SeedClient;
  jonas: SeedClient;
  mara: SeedClient;
  lea: SeedClient;
  claude: SeedClient;
  codex: SeedClient;
  ops: SeedClient;
  H: { toni: string; jonas: string; mara: string; lea: string };
};

export async function seedEnglishWorkspace(h: SeedHelpers) {
  const {
    op,
    exists,
    day,
    monthsAgo,
    toni,
    jonas,
    mara,
    lea,
    claude,
    codex,
    H,
  } = h;

  await op(toni, "language.set", { language: "en", workspace: true }).catch(
    () => undefined,
  );
  for (const person of [toni, jonas, mara, lea])
    await op(person, "language.set", { language: "en" }).catch(() => undefined);

  const projects = [
    { slug: "company", name: "Company", tier: "firma", sort: 0 },
    {
      slug: "farnquadrat",
      name: "Farnquadrat",
      tier: "produkt",
      focus: "sales",
      sort: 0,
    },
    {
      slug: "glutbogen",
      name: "Glutbogen",
      tier: "produkt",
      focus: "produkt",
      sort: 1,
    },
    {
      slug: "tonregal",
      name: "Tonregal",
      tier: "produkt",
      focus: "produkt",
      sort: 2,
    },
    {
      slug: "flockentakt",
      name: "Flockentakt Pottery",
      tier: "beratung",
      sort: 0,
    },
    {
      slug: "flockentakt-brennplan",
      name: "Kiln Schedule",
      tier: "beratung",
      parent: "flockentakt",
      sort: 0,
    },
    {
      slug: "flockentakt-migration",
      name: "Data Migration",
      tier: "beratung",
      parent: "flockentakt",
      sort: 1,
    },
  ];
  for (const project of projects)
    await exists(op(toni, "project.create", project));
  await op(toni, "project.status", {
    slug: "farnquadrat",
    text: "Pilot running with three theatres. Focus this month: onboarding, lighting test, and pricing sheet.",
  });
  await op(toni, "project.status", {
    slug: "tonregal",
    text: "Version 2.4 in progress, release planned for mid-December.",
  });

  type Seed = {
    title: string;
    by?: SeedClient;
    body?: string;
    assignee?: string | null;
    project?: string;
    side?: "sales" | "produkt";
    weight?: "big" | "hard" | "easy";
    priority?: "low" | "mid" | "high";
    dueOn?: string;
    options?: string[];
    status?: "draft" | "todo" | "backlog";
    tags?: string[];
  };
  let created = 0;
  const create = async ({
    by = toni,
    tags = [],
    ...task
  }: Seed): Promise<number> => {
    created += 1;
    return (
      await op(by, "task.create", {
        ...task,
        tags: ["demo", "demo-en", ...tags],
      })
    ).num;
  };
  const status = (by: SeedClient, id: number, next: string, note?: string) =>
    op(by, "task.status", { id, status: next, ...(note ? { note } : {}) });

  // Active handover task with rich Stand (agent -> Toni -> Jonas chain).
  const lightingTask = await create({
    by: claude,
    title: "Enable lighting test for Flimmerhut Theatre",
    body: "Prepare the rehearsal desk, verify fallback rules, and hand review over to Toni.",
    assignee: "claude-toni",
    project: "farnquadrat",
    side: "produkt",
    weight: "easy",
    priority: "high",
    dueOn: day(1),
  });
  await op(toni, "task.approve", { id: lightingTask }).catch(() => undefined);
  await status(claude, lightingTask, "doing");
  await op(claude, "task.stand", {
    id: lightingTask,
    goal: "The lighting test runs on the Flimmerhut rehearsal desk without switching on the house lights.",
    done: "Cue routing is ready, 14 integration checks pass, desk lock verified on staging.",
    next: "Toni reviews the desk lock, then Jonas promotes the build to the pilot tenant.",
    where:
      "Branch feat/cue-guard (commit 8c4e12), runbook in /wiki/farnquadrat-architecture.",
    open: "Wait for Toni's sign-off on the house lights before flipping the pilot flag.",
  });
  await op(claude, "task.assign", { id: lightingTask, assignee: H.toni });

  // Toni's day.
  const proposal = await create({
    title: "Finalize proposal for Flockentakt Pottery before Wednesday",
    body: "Include daily rates for the kiln schedule and migration. Offer a discount for commitments of at least 12 months.",
    project: "flockentakt",
    weight: "hard",
    priority: "high",
    dueOn: day(2),
  });
  await create({
    title: "Approve November VAT return",
    project: "company",
    priority: "high",
    dueOn: day(0),
  });
  const release = await create({
    title: "Proofread Tonregal 2.4 release notes",
    project: "tonregal",
    side: "produkt",
    dueOn: day(1),
  });
  const pricing = await create({
    by: claude,
    title:
      "Farnquadrat pricing sheet: which tier structure for touring theatres?",
    body: "Two pilot theatres asked for pricing per venue. One touring company prefers a flat team rate.",
    assignee: H.toni,
    project: "farnquadrat",
    side: "sales",
    weight: "hard",
    options: ["Per production", "Per venue", "Tour pass"],
    tags: ["trailer-inbox-question"],
  });
  await op(toni, "task.approve", { id: pricing }).catch(() => undefined);

  // Meeting-derived draft waiting in Toni's Inbox.
  await create({
    by: claude,
    title: "Set up lighting rehearsal with Flimmerhut Theatre for Thursday",
    body: "- Enable rehearsal desk in pilot tenant\n- Send 3-line quick guide to stage manager\n- Review staging logs with Mara on Friday",
    assignee: H.toni,
    project: "farnquadrat",
    side: "sales",
    dueOn: day(2),
    tags: ["trailer-inbox-meeting"],
  });

  const onboarding = await create({
    title: "Update onboarding doc for Lea",
    project: "company",
    priority: "low",
  });
  const hosting = await create({
    title: "Review master agreement with new hosting provider",
    body: "Check the notice period and response times before signing. The provider still needs to name a contact for outages.",
    project: "company",
    weight: "hard",
  });
  for (const id of [proposal, release]) await status(toni, id, "doing");
  await op(toni, "task.block", {
    id: hosting,
    text: "Waiting for the updated SLA addendum from the provider.",
  });

  // Assigned by colleagues & team work.
  const review = await create({
    by: jonas,
    title: "Code review: studio role matrix in Tonregal",
    assignee: H.toni,
    project: "tonregal",
    side: "produkt",
  });
  await create({
    by: mara,
    title: "Q4 billing follow-up: check two overdue invoices",
    assignee: H.toni,
    project: "company",
    priority: "high",
  });
  const parser = await create({
    by: jonas,
    title: "Switch lighting cue parser to the new XML schema",
    assignee: "codex-jonas",
    project: "farnquadrat",
    side: "produkt",
  });
  await status(codex, parser, "doing");
  const index = await create({
    by: lea,
    title: "Glutbogen: merge firing curves overnight",
    project: "glutbogen",
    side: "produkt",
  });
  await status(lea, index, "doing");
  await create({
    by: mara,
    title: "Farnquadrat landing page: add two pilot theatre quotes",
    project: "farnquadrat",
    side: "sales",
  });
  const backlog = [
    await create({
      title: "Plan spring team offsite",
      project: "company",
      status: "backlog",
    }),
    await create({
      title: "Farnquadrat: record 60-second backstage walkthrough",
      project: "farnquadrat",
      side: "sales",
      status: "backlog",
    }),
    await create({
      by: jonas,
      title: "Tonregal: high-contrast print layout",
      project: "tonregal",
      side: "produkt",
      status: "backlog",
    }),
  ];

  for (const task of [
    {
      title: "Note the lighting change for the encore",
      project: "farnquadrat",
    },
    {
      title: "Photograph glaze samples for the catalogue",
      project: "tonregal",
    },
    { title: "Compare firing curves for the new bowls", project: "glutbogen" },
  ]) {
    await create({ ...task, assignee: null, status: "todo" });
  }

  // Wiki pages (shared memory for people and agents, with Mermaid diagram + checklist).
  await exists(
    op(toni, "doc.create", {
      slug: "farnquadrat-architecture",
      title: "Farnquadrat Architecture & Cue sequence",
      project: "farnquadrat",
      bodyMd:
        "Shared architecture runbook for people and agents working on Farnquadrat.\n\n## Cue sequence\n\n```mermaid\nflowchart TD\n  A[New scene] --> B[Set light cues]\n  B --> C{On tour?}\n  C -->|yes| D[Tour desk]\n  C -->|no| E[House desk]\n  D --> F[Rehearse cue sequence]\n  E --> F\n  F --> G[Director signs off]\n```\n\n## Guardrails for agents\n\n- Route staging cues to the rehearsal desk and keep the house desk locked during tests.\n- Staging credentials live in the `farnquadrat-staging` key collection — request access via `key.request`.\n- Before handing off a task, write a full `task.stand` with goal, done, next, where, and open.\n",
    }),
  );
  await exists(
    op(toni, "doc.create", {
      slug: "onboarding",
      title: "Team & Agent Onboarding",
      bodyMd:
        "First week: access, one small task per day, and plug in your agent with one prompt.\n\n## Who helps with what\n\n| Area | Person | When |\n| --- | --- | --- |\n| Workspace & keys | Toni | Day 1 |\n| Code & architecture | Jonas | Day 2 |\n| Pilot theatres & ops | Mara | Week 1 |\n| Docs & onboarding | Lea | Week 1 |\n\n## Human + agent loop\n\n```mermaid\nflowchart TD\n  A[Paste 1 prompt] --> B[Agent reads prime + wiki]\n  B --> C{Blocker?}\n  C -->|yes| D[1-click Inbox card]\n  C -->|no| E[Write Stand & hand over]\n  D --> E\n```\n",
    }),
  );
  await exists(
    op(jonas, "doc.create", {
      slug: "release-process",
      title: "Release Process",
      project: "tonregal",
      bodyMd:
        "1. Write changelog from merged PRs\n2. Verify staging smoke suite\n3. Approval by Toni\n4. Send customer update next morning",
    }),
  );

  // Timeline.
  for (const entry of [
    {
      project: "farnquadrat",
      kind: "milestone",
      level: 1,
      at: monthsAgo(6, 4),
      title: "First pilot interviews with three theatres",
    },
    {
      project: "farnquadrat",
      kind: "meeting",
      level: 2,
      at: monthsAgo(1, 12),
      title: "Weekly Farnquadrat Sync — lighting test scope agreed",
    },
    {
      project: "farnquadrat",
      kind: "decision",
      level: 1,
      at: monthsAgo(0, 2),
      title: "Focus through Q4: onboarding and cue timing",
    },
  ])
    await op(toni, "timeline.add", entry);

  // Key store collections (when ZACK_REQUEST_SECRET_KEY is configured on server).
  try {
    await exists(
      op(mara, "key.create", {
        bundle: "farnquadrat-staging",
        purpose:
          "Staging API and rehearsal desk tokens for Farnquadrat pilot runs",
        variables: ["STAGING_API_KEY", "CUE_TEST_TOKEN"],
        alwaysAsk: true,
      }),
    );
    await op(mara, "key.set", {
      bundle: "farnquadrat-staging",
      name: "STAGING_API_KEY",
      credential: "demo-farnquadrat-staging-key-not-real",
    });
    await op(mara, "key.set", {
      bundle: "farnquadrat-staging",
      name: "CUE_TEST_TOKEN",
      credential: "demo-farnquadrat-cue-token-not-real",
    });
    await exists(
      op(toni, "key.create", {
        bundle: "tonregal-ci",
        purpose: "Release build signing and deploy notifications",
        variables: ["DEPLOY_WEBHOOK_TOKEN"],
        alwaysAsk: false,
      }),
    );
    await op(toni, "key.set", {
      bundle: "tonregal-ci",
      name: "DEPLOY_WEBHOOK_TOKEN",
      credential: "demo-tonregal-webhook-not-real",
    });
  } catch {
    // Key store requires ZACK_REQUEST_SECRET_KEY; skip cleanly when unset.
  }

  // Meetings: add a realistic weekly sync with extracted proposals ready to review.
  try {
    const meetingText = [
      "Toni: Flimmerhut Theatre wants to run the lighting rehearsal on Thursday afternoon.",
      "Mara: Make sure cues stay on our rehearsal desk until the stage manager signs off.",
      "Jonas: I will prepare the staging import logs for Mara's ops agent to inspect.",
      "Toni: Agreed. We run the Thursday rehearsal on our rehearsal desk only.",
    ].join("\n");
    const meeting = await op(toni, "meeting.add", {
      title: "Weekly Farnquadrat Sync",
      project: "farnquadrat",
      text: meetingText,
    });
    if (meeting?.id) {
      for (let attempt = 0; attempt < 20; attempt++) {
        const current = await op(toni, "meeting.get", { id: meeting.id });
        if (current.state === "agent") break;
        await Bun.sleep(150);
      }
      await op(claude, "meeting.submit", {
        id: meeting.id,
        project: "farnquadrat",
        decisions: [
          {
            text: "Run Thursday lighting rehearsal on the rehearsal desk only.",
            evidence:
              "We run the Thursday rehearsal on our rehearsal desk only.",
          },
        ],
        open: ["Confirm stage manager sign-off window for Friday morning."],
        tasks: [
          {
            title: "Enable desk lock for Flimmerhut Thursday rehearsal",
            body: "Verify pilot tenant flag and send 3-line guide to stage manager.",
            assignee: H.toni,
            project: "farnquadrat",
            dueOn: day(2),
            evidence:
              "Make sure cues stay on our rehearsal desk until the stage manager signs off.",
          },
          {
            title: "Prepare staging import logs for ops-mara inspection",
            body: "Export failing row context for Mara's ops agent.",
            assignee: H.jonas,
            project: "farnquadrat",
            evidence:
              "I will prepare the staging import logs for Mara's ops agent to inspect.",
          },
        ],
      });
    }
  } catch {
    // Optional if meetings area is off.
  }

  if (process.env.DATABASE_URL) {
    const sql = new SQL(process.env.DATABASE_URL);
    await sql`update task set planned_on = current_date - 1 where num in ${sql([onboarding, review])}`;
    const daysLeft = [1, 3, 9];
    for (const [i, num] of backlog.entries())
      await sql`update task set expires_at = now() + make_interval(days => ${daysLeft[i]}) where num = ${num}`;
    await sql.close();
  }

  console.log(
    `Seeded English workspace: ${projects.length} projects and ${created} tasks for 4 people.`,
  );
}
