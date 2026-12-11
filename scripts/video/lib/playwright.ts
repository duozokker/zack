import { existsSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { captureSignal } from "./lifecycle.ts";

export type PlaywrightModule = {
  // biome-ignore lint/suspicious/noExplicitAny: dynamically resolved playwright module
  chromium: any;
};

/**
 * Resolves Playwright without adding it to package.json.
 * Checks PW env var, workspace node_modules, and npm's npx cache.
 */
export function loadPlaywright(): PlaywrightModule {
  const require = createRequire(import.meta.url);
  const candidates: string[] = [];
  if (process.env.PW) candidates.push(resolve(process.env.PW));
  candidates.push("playwright");

  const npxRoot = join(homedir(), ".npm", "_npx");
  if (existsSync(npxRoot)) {
    for (const entry of readdirSync(npxRoot)) {
      const candidate = join(npxRoot, entry, "node_modules", "playwright");
      if (existsSync(candidate)) candidates.push(candidate);
    }
  }

  for (const candidate of candidates) {
    try {
      const mod = require(candidate) as PlaywrightModule;
      if (mod?.chromium) return mod;
    } catch {
      // Try the next resolution candidate.
    }
  }

  throw new Error(
    "Playwright not found. Set PW=/path/to/node_modules/playwright or install playwright.",
  );
}

export async function launchDemoBrowser(locale?: string) {
  const signal = captureSignal();
  signal?.throwIfAborted();
  const { chromium } = loadPlaywright();
  const home = mkdtempSync(join(tmpdir(), "zack-video-browser-"));
  const clean = () => rmSync(home, { recursive: true, force: true });
  try {
    const browser = await chromium.launch({
      args: ["--disable-gpu-sandbox", ...(locale ? [`--lang=${locale}`] : [])],
      // The capture lifecycle owns process signals.
      handleSIGINT: false,
      handleSIGTERM: false,
      env: {
        HOME: home,
        PATH: process.env.PATH,
        ...(locale
          ? { LANGUAGE: locale, LANG: `${locale.replace("-", "_")}.UTF-8` }
          : {}),
      },
    });
    const interrupt = () => {
      void browser.close().catch(() => {});
    };
    signal?.addEventListener("abort", interrupt, { once: true });
    browser.once("disconnected", () => {
      signal?.removeEventListener("abort", interrupt);
      clean();
    });
    if (signal?.aborted) {
      await browser.close();
      signal.throwIfAborted();
    }
    return browser;
  } catch (error) {
    clean();
    throw error;
  }
}
