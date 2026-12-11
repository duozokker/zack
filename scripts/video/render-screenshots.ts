/**
 * Captures the six core README product screenshots (plus Heute) from the live
 * Zack web app with fictional demo data, at 1440 px desktop and 390 px mobile
 * (dark theme only — Zack is dark-only per docs/DESIGN.md).
 *
 * Usage:
 *   bun run screenshots
 */
import { mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { SQL } from "bun";
import { withCaptureSignals } from "./lib/lifecycle.ts";
import { launchDemoBrowser } from "./lib/playwright.ts";
import {
  ensureDevServer,
  REPO_ROOT,
  resetInteractiveDemoState,
  signInContext,
} from "./lib/server.ts";

const SCREENS_DIR = resolve(REPO_ROOT, "apps/web/docs/screens");
const DESKTOP_SLOTS_DIR = resolve(SCREENS_DIR, "desktop");
const MANIFEST_PATH = resolve(REPO_ROOT, "docs/trailer/screenshots.json");
const BRAND = JSON.parse(
  readFileSync(resolve(REPO_ROOT, "scripts/video/brand.json"), "utf8"),
) as { demoOrigin: string };

type ScreenSpec = {
  id: string;
  title: string;
  route: string;
  mobileRoute?: string;
  desktopSlot: string;
  desktopScene: string;
  redesignWatch: string;
  // biome-ignore lint/suspicious/noExplicitAny: playwright Page
  prepare?: (page: any, mobile: boolean) => Promise<void>;
};

// Rewrites local dev origin inside the onboarding prompt preview so screenshots
// never show http://localhost:<port>.
// biome-ignore lint/suspicious/noExplicitAny: playwright Page
async function sanitizeDemoOrigin(page: any, baseUrl: string) {
  await page.evaluate(
    ({ from, to }: { from: string; to: string }) => {
      for (const el of document.querySelectorAll("pre, code")) {
        if (el.textContent?.includes(from)) {
          el.textContent = el.textContent.replaceAll(from, to);
        }
      }
    },
    { from: baseUrl, to: BRAND.demoOrigin },
  );
}

// Finds the active scrollable element inside the app shell and sets scrollTop.
// biome-ignore lint/suspicious/noExplicitAny: playwright Page
async function scrollMainTo(page: any, top: number) {
  await page.evaluate((y: number) => {
    const candidates = [
      document.querySelector("main"),
      ...Array.from(
        document.querySelectorAll<HTMLElement>("div, main, section"),
      ),
      document.scrollingElement as HTMLElement | null,
    ].filter((el): el is HTMLElement => {
      if (!el) return false;
      if (el.scrollHeight <= el.clientHeight + 40) return false;
      const ov = getComputedStyle(el).overflowY;
      return (
        el === document.scrollingElement ||
        ov === "auto" ||
        ov === "scroll" ||
        ov === "overlay"
      );
    });
    // Prefer the widest scrollable pane (the main content area, not the left rail).
    candidates.sort((a, b) => b.clientWidth - a.clientWidth);
    const target = candidates[0] ?? (document.scrollingElement as HTMLElement);
    target.scrollTo({ top: y, behavior: "instant" });
  }, top);
}

// biome-ignore lint/suspicious/noExplicitAny: playwright Page
async function scrollElementToTop(page: any, id: string, offsetPx = 28) {
  await page.evaluate(
    ({ targetId, pad }: { targetId: string; pad: number }) => {
      const el = document.getElementById(targetId);
      if (!el) return;
      let scroller: HTMLElement | null = el.parentElement;
      while (scroller && scroller !== document.body) {
        const ov = getComputedStyle(scroller).overflowY;
        if (
          (ov === "auto" || ov === "scroll" || ov === "overlay") &&
          scroller.scrollHeight > scroller.clientHeight + 20
        ) {
          break;
        }
        scroller = scroller.parentElement;
      }
      if (!scroller || scroller === document.body) {
        const rect = el.getBoundingClientRect();
        window.scrollBy({ top: rect.top - pad, behavior: "instant" });
      } else {
        const scrollerRect = scroller.getBoundingClientRect();
        const elRect = el.getBoundingClientRect();
        scroller.scrollTop += elRect.top - scrollerRect.top - pad;
      }
    },
    { targetId: id, pad: offsetPx },
  );
}

const SPECS: ScreenSpec[] = [
  {
    id: "plugin",
    title: "The plug-in moment (copy one prompt to onboard any agent)",
    route: "/agents",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-setup.png",
    desktopScene: "setup",
    redesignWatch: "UI language and navigation",
    prepare: async (page) => {
      await page
        .getByRole("button", { name: /Prompt kopieren|Copy prompt/i })
        .first()
        .waitFor();
    },
  },
  {
    id: "inbox",
    title: "Inbox with a waiting agent question (3 numbered choices)",
    route: "/inbox",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-inbox.png",
    desktopScene: "inbox",
    redesignWatch: "UI language and navigation",
    prepare: async (page) => {
      await page
        .locator("button:visible", { hasText: /Pro Spielort/i })
        .first()
        .waitFor();
    },
  },
  {
    id: "project-timeline",
    title: "Project with status for agents and real-gap timeline",
    route: "/projekte/farnquadrat?tab=timeline",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-project.png",
    desktopScene: "project",
    redesignWatch: "UI language",
    prepare: async (page, mobile) => {
      await page.locator("text=Farnquadrat >> visible=true").first().waitFor();
      if (mobile) {
        await scrollMainTo(page, 390);
        await page.waitForTimeout(250);
      }
    },
  },
  {
    id: "wiki",
    title: "Shared wiki with table, Mermaid flowchart and interactive artifact",
    route: "/wiki/onboarding",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-wiki.png",
    desktopScene: "wiki",
    redesignWatch: "Wiki layout, UI language and navigation",
    prepare: async (page, mobile) => {
      await page.locator("text=Onboarding >> visible=true").first().waitFor();
      // Wait for client TipTap hydration + Mermaid SVG + interactive HTML artifact.
      await page
        .locator('svg[id^="zack-mermaid"]')
        .first()
        .waitFor({ timeout: 15000 });
      await page.waitForTimeout(700);
      if (!mobile) {
        await scrollMainTo(page, 260);
        await page.waitForTimeout(250);
      }
    },
  },
  {
    id: "time",
    title: "Time tracking on the same projects and tasks",
    route: "/zeit?tab=woche",
    mobileRoute: "/zeit?tab=tag",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-time.png",
    desktopScene: "zeit-week",
    redesignWatch: "Time tracking layout, UI language and navigation",
    prepare: async (page) => {
      await page.getByRole("region", { name: "Woche", exact: true }).waitFor();
      await page.waitForTimeout(350);
    },
  },
  {
    id: "agents",
    title: "Connected agents, tokens, runner dispatch and recent agent work",
    route: "/agents",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-agents.png",
    desktopScene: "verlauf",
    redesignWatch: "UI language and navigation",
    prepare: async (page) => {
      await page.locator("text=claude-toni >> visible=true").first().waitFor();
      await scrollElementToTop(page, "my-agents", 32);
      await page.waitForTimeout(300);
    },
  },
  {
    id: "today",
    title: "Today (primary daily list, embedded at top of README)",
    route: "/",
    desktopSlot: "apps/web/docs/screens/desktop/desktop-today.png",
    desktopScene: "today",
    redesignWatch: "UI language and navigation",
    prepare: async (page) => {
      await page.locator("text=Flockentakt >> visible=true").first().waitFor();
    },
  },
];

export async function runScreenshots() {
  const started = performance.now();
  mkdirSync(SCREENS_DIR, { recursive: true });
  mkdirSync(DESKTOP_SLOTS_DIR, { recursive: true });

  const server = await ensureDevServer();
  let browser: Awaited<ReturnType<typeof launchDemoBrowser>>;

  const manifestEntries: Array<{
    id: string;
    title: string;
    route: string;
    desktop: string;
    desktopBytes: number;
    mobile: string;
    mobileBytes: number;
    desktopAppSlot: string;
    desktopAppScene: string;
    redesignWatch: string;
  }> = [];

  try {
    await resetInteractiveDemoState(server.databaseUrl);
    // Show the seeded pricing question as the active card on both viewports.
    const sql = new SQL(server.databaseUrl);
    try {
      await sql`update inbox_item set cleared_at = now()
        where cleared_at is null and actor_id = (select id from actor where handle = 'toni')
          and task_id is distinct from (select id from task where 'trailer-inbox-question' = any(tags) limit 1)`;
    } finally {
      await sql.close();
    }
    browser = await launchDemoBrowser();
    const viewports = [
      { key: "1440", width: 1440, height: 900, scale: 1, mobile: false },
      { key: "390", width: 390, height: 844, scale: 2, mobile: true },
    ] as const;

    const sizes = new Map<string, { desktop: number; mobile: number }>();

    for (const vp of viewports) {
      const ctx = await browser.newContext({
        viewport: { width: vp.width, height: vp.height },
        deviceScaleFactor: vp.scale,
        colorScheme: "dark",
        hasTouch: vp.mobile,
        isMobile: vp.mobile,
      });
      await signInContext(ctx, server.baseUrl, server.ownerEmail, server.otp);
      const page = await ctx.newPage();

      for (const spec of SPECS) {
        const route =
          vp.mobile && spec.mobileRoute ? spec.mobileRoute : spec.route;
        await page.goto(`${server.baseUrl}${route}`, {
          waitUntil: "load",
        });
        await page.evaluate(() => document.fonts.ready);
        await page.waitForTimeout(450);
        await sanitizeDemoOrigin(page, server.baseUrl);
        if (spec.prepare) await spec.prepare(page, vp.mobile);
        await sanitizeDemoOrigin(page, server.baseUrl);

        const filename = `${spec.id}-${vp.key}.jpg`;
        const outPath = resolve(SCREENS_DIR, filename);
        await page.screenshot({
          path: outPath,
          type: "jpeg",
          quality: 84,
        });
        const bytes = statSync(outPath).size;
        const entry = sizes.get(spec.id) ?? { desktop: 0, mobile: 0 };
        if (vp.mobile) entry.mobile = bytes;
        else entry.desktop = bytes;
        sizes.set(spec.id, entry);
        console.log(
          `  [screen] apps/web/docs/screens/${filename} (${Math.round(bytes / 1024)} KB)`,
        );
      }
      await ctx.close();
    }

    for (const spec of SPECS) {
      const s = sizes.get(spec.id) ?? { desktop: 0, mobile: 0 };
      manifestEntries.push({
        id: spec.id,
        title: spec.title,
        route: spec.route,
        desktop: `apps/web/docs/screens/${spec.id}-1440.jpg`,
        desktopBytes: s.desktop,
        mobile: `apps/web/docs/screens/${spec.id}-390.jpg`,
        mobileBytes: s.mobile,
        desktopAppSlot: spec.desktopSlot,
        desktopAppScene: spec.desktopScene,
        redesignWatch: spec.redesignWatch,
      });
    }

    const manifest = {
      generatedAt: new Date().toISOString(),
      themes: ["dark"],
      lookNote:
        "Captured in the default look, Glut im Glas (dark). The plain looks in docs/DESIGN.md are not captured.",
      viewports: { desktop: "1440x900", mobile: "390x844" },
      screenshots: manifestEntries,
      desktopCapture: {
        script: "apps/desktop/scripts/smoke.py",
        slotsDir: "apps/web/docs/screens/desktop/",
        howToFill:
          "Build the Rune debug binary once (`cd apps/desktop && cargo build --locked`), run `python3 apps/desktop/scripts/smoke.py target/debug/zack-desktop`, then copy or snap each scene (`today`, `inbox`, `project`, `wiki`, `zeit-week`, `verlauf`, `setup`) into the matching slot under `apps/web/docs/screens/desktop/`.",
      },
    };
    mkdirSync(resolve(MANIFEST_PATH, ".."), { recursive: true });
    writeFileSync(
      MANIFEST_PATH,
      `${JSON.stringify(manifest, null, 2)}\n`,
      "utf8",
    );

    const desktopReadme = `# Desktop-App Screenshot Slots

Native Rune desktop screenshots are kept out of the web render step so the web
pipeline runs without compiling Rust. After building the desktop binary, fill
these named slots with the headless capture driver (\`apps/desktop/scripts/smoke.py\`):

| Slot file             | Scene (\`--scene\`)                  | What it shows                                 |
| --------------------- | ---------------------------------- | --------------------------------------------- |
| \`desktop-setup.png\`   | \`setup\`                            | Plug-in / sign-in setup sheet                 |
| \`desktop-inbox.png\`   | \`inbox\`                            | Native card stack with waiting agent question |
| \`desktop-project.png\` | \`project\`                          | Project view with status and timeline         |
| \`desktop-wiki.png\`    | \`wiki\`                             | Native wiki reader                            |
| \`desktop-time.png\`    | \`zeit-week\`                        | Native time tracking sheet                    |
| \`desktop-agents.png\`  | \`verlauf\` / \`team\`                 | Recent agent actions & live activity          |
| \`desktop-today.png\`   | \`today\`                            | Native Today list                             |

## How to fill the slots

\`\`\`sh
cd apps/desktop
cargo build --locked
python3 scripts/smoke.py target/debug/zack-desktop

# Copy captured headless frames into the README slots:
cp out/setup.png   ../web/docs/screens/desktop/desktop-setup.png
cp out/inbox.png   ../web/docs/screens/desktop/desktop-inbox.png
cp out/project.png ../web/docs/screens/desktop/desktop-project.png
cp out/wiki.png    ../web/docs/screens/desktop/desktop-wiki.png
cp out/zeit-week.png ../web/docs/screens/desktop/desktop-time.png
cp out/verlauf.png ../web/docs/screens/desktop/desktop-agents.png
cp out/today.png   ../web/docs/screens/desktop/desktop-today.png
\`\`\`

You can also capture any single slot directly at 2× scale with the same flags
\`smoke.py\` passes to the binary:

\`\`\`sh
apps/desktop/target/debug/zack-desktop --mock --scale 2 --scene inbox --settle \\
  --snap apps/web/docs/screens/desktop/desktop-inbox.png
\`\`\`
`;
    writeFileSync(
      resolve(DESKTOP_SLOTS_DIR, "README.md"),
      desktopReadme,
      "utf8",
    );

    const secs = ((performance.now() - started) / 1000).toFixed(1);
    console.log(
      `[screenshots] Done in ${secs}s (${manifestEntries.length * 2} images + manifest + desktop slots).`,
    );
    return manifestEntries;
  } finally {
    try {
      await browser?.close();
    } finally {
      await server.stop();
    }
  }
}

if (import.meta.main) {
  withCaptureSignals(runScreenshots).catch((err) => {
    console.error(err);
    process.exit(1);
  });
}
