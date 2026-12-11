/**
 * Captures the web app screens in apps/web/docs/screens from the German demo
 * workspace (scripts/seed-demo.ts, invented people and companies), at 1440 x
 * 900 and at 390 x 844 (2x).
 *
 * Usage:
 *   bun --no-env-file scripts/video/render-screens.ts [id ...]
 *
 * Needs Playwright (see scripts/video/lib/playwright.ts) and the development
 * Postgres from `bun run dev:db`; it starts its own server on a temporary
 * database and drops it afterwards.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { SQL } from "bun";
import { showDemoValues } from "./lib/demo-values.ts";
import { withCaptureSignals } from "./lib/lifecycle.ts";
import { launchDemoBrowser } from "./lib/playwright.ts";
import { ensureDevServer, REPO_ROOT, signInContext } from "./lib/server.ts";

const SCREENS_DIR = resolve(REPO_ROOT, "apps/web/docs/screens");

// biome-ignore lint/suspicious/noExplicitAny: playwright Page
type Page = any;
type Numbers = Record<"open" | "blocked", number>;
type Screen = {
  id: string;
  /** Which viewports this screen is taken at. */
  sizes: ("1440" | "390")[];
  route: (n: Numbers) => string;
  signedOut?: boolean;
  userAgent?: string;
  prepare?: (page: Page, mobile: boolean) => Promise<void>;
  /** Undoes what prepare changed, so later screens see the same workspace. */
  after?: (page: Page) => Promise<void>;
};

const both = ["1440", "390"] as ("1440" | "390")[];
const wide = ["1440"] as ("1440" | "390")[];
const mac =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 Chrome/140.0.0.0 Safari/537.36";
const phone =
  "Mozilla/5.0 (Linux; Android 15; Mobile) AppleWebKit/537.36 Chrome/140.0.0.0 Mobile Safari/537.36";
const linux =
  "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

const { demoOrigin } = JSON.parse(
  readFileSync(resolve(REPO_ROOT, "scripts/video/brand.json"), "utf8"),
) as { demoOrigin: string };

async function key(page: Page, combo: string) {
  await page.keyboard.press(combo);
  await page.waitForTimeout(500);
}

async function search(page: Page, mobile: boolean, query: string) {
  if (mobile) {
    await page.getByRole("button", { name: /Mehr/ }).last().click();
    await page.getByRole("dialog").getByText("Suchen", { exact: true }).click();
  } else {
    await page.getByRole("button", { name: "Suchen und Befehle" }).click();
  }
  await page.getByRole("dialog").locator("input:visible").first().fill(query);
}

const taskPanel = (page: Page) =>
  page.getByRole("button", { name: "Weitere Aktionen", exact: true }).waitFor();

const SCREENS: Screen[] = [
  { id: "heute", sizes: both, route: () => "/" },
  { id: "inbox", sizes: both, route: () => "/inbox" },
  {
    id: "panel",
    sizes: both,
    route: (n) => `/?t=${n.open}`,
    prepare: taskPanel,
  },
  {
    id: "panel-blocked",
    sizes: wide,
    route: (n) => `/?t=${n.blocked}`,
    prepare: taskPanel,
  },
  {
    id: "composer",
    sizes: both,
    route: () => "/",
    prepare: async (page) => {
      await page
        .getByRole("button", { name: /Neue Aufgabe/ })
        .first()
        .click();
      await page.waitForTimeout(500);
      await page.keyboard.type("Angebot für Glutbogen nachfassen", {
        delay: 10,
      });
      await page.waitForTimeout(400);
    },
  },
  {
    id: "palette",
    sizes: both,
    route: () => "/",
    prepare: async (page, mobile) => {
      await search(page, mobile, "farn");
      await page.waitForTimeout(800);
    },
  },
  {
    id: "help",
    sizes: wide,
    route: () => "/",
    prepare: async (page) => {
      await page
        .getByRole("button", { name: "Konto", exact: true })
        .last()
        .click();
      await page.getByText("Tastenkürzel", { exact: true }).last().click();
      await page.getByRole("dialog").waitFor();
    },
  },
  { id: "pinnwand", sizes: both, route: () => "/pinnwand" },
  { id: "backlog", sizes: both, route: () => "/backlog" },
  { id: "alle-board", sizes: both, route: () => "/alle?ansicht=board" },
  { id: "alle-list", sizes: both, route: () => "/alle?ansicht=list" },
  {
    id: "alle-table",
    sizes: wide,
    route: () => "/alle?ansicht=table",
    prepare: (page) =>
      page.locator("tbody tr[aria-selected]").first().waitFor(),
  },
  {
    id: "filter",
    sizes: wide,
    route: () => "/alle?ansicht=list",
    prepare: async (page) => {
      await page
        .getByRole("button", { name: /Filter/ })
        .first()
        .click();
      await page.waitForTimeout(500);
    },
  },
  { id: "projekte", sizes: wide, route: () => "/projekte" },
  { id: "projekt", sizes: both, route: () => "/projekte/farnquadrat" },
  {
    id: "timeline",
    sizes: wide,
    route: () => "/projekte/farnquadrat?tab=timeline",
    prepare: (page) =>
      page.locator("[data-entry]:not([inert])").first().waitFor(),
  },
  {
    id: "graph",
    sizes: both,
    route: () => "/projekte/farnquadrat?tab=graph",
    prepare: async (page, mobile) => {
      const link = mobile
        ? page.getByText("verbunden mit", { exact: true })
        : page.locator(".react-flow__node");
      await link.first().waitFor();
    },
  },
  { id: "team", sizes: both, route: () => "/team" },
  { id: "verlauf", sizes: both, route: () => "/verlauf" },
  { id: "wiki-home", sizes: wide, route: () => "/wiki" },
  {
    id: "wiki",
    sizes: both,
    route: () => "/wiki/farnquadrat-architektur",
    prepare: (page) => page.locator(".wiki-diagram svg").first().waitFor(),
  },
  {
    id: "wiki-diagram",
    sizes: wide,
    route: () => "/wiki/onboarding",
    prepare: async (page) => {
      const diagram = page.locator(".wiki-diagram").first();
      await diagram.locator("svg").waitFor();
      await diagram.evaluate((node) =>
        node.scrollIntoView({ block: "center", behavior: "instant" }),
      );
    },
  },
  { id: "agents", sizes: both, route: () => "/agents" },
  {
    id: "agents-runner",
    sizes: wide,
    route: () => "/agents",
    prepare: async (page) => {
      const summary = page
        .locator("summary")
        .filter({ hasText: "Zustellung · Runner" })
        .first();
      await summary.click();
      await summary.evaluate((node) =>
        node
          .closest("details")
          ?.scrollIntoView({ block: "center", behavior: "instant" }),
      );
    },
  },
  {
    id: "settings",
    sizes: both,
    route: () => "/",
    prepare: async (page, mobile) => {
      await key(page, "Control+k");
      const palette = page.getByRole("dialog");
      await palette.locator("input").fill("Einstellungen");
      await key(page, "Enter");
      const dialog = page.getByRole("dialog", { name: "Einstellungen" });
      await dialog.waitFor();
      const lastControl = mobile
        ? dialog.getByRole("switch", { name: "Hub", exact: true })
        : dialog.getByRole("textbox", { name: "Name", exact: true });
      await lastControl.evaluate(
        (control, inset) => {
          const row = control.closest("label") ?? control;
          const scroll = row.closest<HTMLElement>(".overflow-y-auto");
          if (!scroll) throw new Error("Missing settings scroll area");
          scroll.scrollTop +=
            row.getBoundingClientRect().bottom -
            scroll.getBoundingClientRect().bottom +
            inset;
        },
        mobile ? 8 : 16,
      );
      await page.waitForTimeout(350);
    },
  },
  {
    id: "toast",
    sizes: wide,
    route: () => "/",
    prepare: async (page) => {
      await page
        .getByRole("checkbox")
        .or(page.getByRole("button", { name: /erledigt/i }))
        .first()
        .click();
      await page.waitForTimeout(600);
    },
    after: (page) => key(page, "Control+z"),
  },
  {
    id: "transcript",
    sizes: both,
    route: () => "/",
    prepare: async (page) => {
      await page.keyboard.press("Control+k");
      await page
        .getByRole("dialog")
        .locator("input:visible")
        .first()
        .fill("Transkript");
      await page.getByText("Transkript hier ablegen", { exact: true }).click();
      const dialog = page.getByRole("dialog");
      await dialog.locator('input[type="file"]').setInputFiles({
        name: "Lichtprobe.txt",
        mimeType: "text/plain",
        buffer: Buffer.from(
          "Toni: Wir verschieben die Migration auf nächste Woche.\nJonas: Ich schreibe das Angebot bis Freitag.",
        ),
      });
      await dialog.getByText("Lichtprobe.txt", { exact: true }).waitFor();
      await dialog.locator('input[type="date"]').fill("2026-12-10");
      await dialog.locator('input[type="date"]').blur();
    },
  },
  {
    id: "more",
    sizes: ["390"],
    route: () => "/",
    prepare: async (page) => {
      await page.getByRole("button", { name: /Mehr/ }).last().click();
      await page.waitForTimeout(600);
    },
  },
  {
    id: "desktop-app",
    sizes: both,
    route: () => "/desktop-app",
    userAgent: mac,
    prepare: async (page, mobile) => {
      await page.locator("#download-others").waitFor();
      if (!mobile)
        await page.evaluate(() => {
          document.documentElement.style.zoom = "0.9";
        });
    },
  },
  {
    id: "desktop-app-linux",
    sizes: wide,
    route: () => "/desktop-app",
    userAgent: linux,
    prepare: (page) => page.locator("#download-others").waitFor(),
  },
  { id: "login", sizes: both, route: () => "/login", signedOut: true },
];

async function taskNumbers(databaseUrl: string): Promise<Numbers> {
  const sql = new SQL(databaseUrl);
  try {
    // These markers keep the seed idempotent. Only the disposable capture database drops them.
    await sql`update task set tags = array_remove(array_remove(tags, 'demo'), 'demo-de') where 'demo' = any(tags)`;
    const first = async (query: Promise<{ num: number }[]>) => {
      const row = (await query)[0];
      if (!row) throw new Error("Missing sample task for panel capture");
      return row.num;
    };
    return {
      open: await first(sql`
        select t.num from task t
        where t.status = 'doing'
          and exists (select 1 from comment c where c.task_id = t.id)
        order by t.num limit 1`),
      blocked: await first(sql`
        select num from task where blocker is not null and status <> 'done'
        order by num limit 1`),
    };
  } finally {
    await sql.close();
  }
}

await withCaptureSignals(async () => {
  const only = new Set(process.argv.slice(2));
  const screens = SCREENS.filter((s) => only.size === 0 || only.has(s.id));
  const server = await ensureDevServer({
    lang: "de",
    desktopRelease: screens.some((s) => s.id.startsWith("desktop-app")),
  });
  try {
    const numbers = await taskNumbers(server.databaseUrl);
    console.log(`[screens] tasks ${JSON.stringify(numbers)}`);
    const browser = await launchDemoBrowser("de-DE");
    try {
      for (const size of ["1440", "390"] as const) {
        const mobile = size === "390";
        for (const screen of screens.filter((s) => s.sizes.includes(size))) {
          const context = await browser.newContext({
            viewport: mobile
              ? { width: 390, height: 844 }
              : { width: 1440, height: 900 },
            deviceScaleFactor: mobile ? 2 : 1,
            colorScheme: "dark",
            hasTouch: mobile,
            isMobile: mobile,
            locale: "de-DE",
            timezoneId: "Europe/Berlin",
            ...(mobile
              ? { userAgent: phone }
              : screen.userAgent
                ? { userAgent: screen.userAgent }
                : {}),
          });
          if (!screen.signedOut)
            await signInContext(
              context,
              server.baseUrl,
              server.ownerEmail,
              server.otp,
            );
          const page = await context.newPage();
          await page.goto(`${server.baseUrl}${screen.route(numbers)}`, {
            waitUntil: "load",
          });
          await page.evaluate(() => document.fonts.ready);
          await page.waitForLoadState("networkidle");
          await showDemoValues(page, server.baseUrl, demoOrigin);
          await screen.prepare?.(page, mobile);
          await showDemoValues(page, server.baseUrl, demoOrigin);
          const path = resolve(SCREENS_DIR, `${screen.id}-${size}.jpg`);
          await page.screenshot({
            path,
            type: "jpeg",
            quality: 84,
            animations: screen.id === "settings" ? "allow" : "disabled",
          });
          console.log(`[screens] ${screen.id}-${size}.jpg`);
          await screen.after?.(page);
          await page.waitForTimeout(600);
          await context.close();
        }
      }
    } finally {
      await browser.close();
    }
  } finally {
    await server.stop();
  }
});
