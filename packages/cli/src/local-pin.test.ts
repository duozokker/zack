import { createHash } from "node:crypto";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { afterAll, expect, it, vi } from "vitest";

// The config directory is read when the client module loads.
const home = vi.hoisted(() => {
  const path = `${process.env.TMPDIR ?? "/tmp"}/zack-pin-${process.pid}`;
  process.env.XDG_CONFIG_HOME = path;
  return path;
});
const { executableClaim, pinPath, update } = await import("./local.ts");

afterAll(async () => {
  await rm(home, { recursive: true, force: true });
});

it("takes no code from a server other than the one it was installed from", async () => {
  // Never the real config of the machine running the test.
  expect(pinPath().startsWith(home)).toBe(true);
  await mkdir(join(home, "zack"), { recursive: true });
  await writeFile(pinPath(), "https://installed.example.test\n");
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  try {
    const result = await update("https://other.example.test");
    expect(result.updated).toBe(false);
    expect(result.note).toContain("https://installed.example.test");
    expect(result.note).toContain("to switch on purpose");
    expect(fetch).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
  }
});

it("does not replace itself when it does not know where it was installed from", async () => {
  await rm(pinPath(), { force: true });
  const version = "9.9.9+git.abcdef0";
  const fetch = vi.fn(
    async () =>
      new Response(
        JSON.stringify({
          version,
          sha256: "a".repeat(64),
          bundle: `/cli/zack-${version}.mjs`,
          tarball: `/cli/zack-${version}.tgz`,
        }),
      ),
  );
  vi.stubGlobal("fetch", fetch);
  try {
    const result = await update("https://prompt.example.test");
    expect(result.updated).toBe(false);
    expect(result.note).toContain("does not know which server");
    expect(result.note).toContain("to switch on purpose");
    // It read the release list, and fetched no code.
    expect(fetch).toHaveBeenCalledTimes(1);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("serializes concurrent replacements and leaves a foreground work claim alone", async () => {
  const argv = process.argv[1];
  try {
    vi.stubEnv("HOME", home);
    const dest = join(home, ".local/bin/zack");
    await mkdir(join(home, ".local/bin"), { recursive: true });
    const origin = "http://127.0.0.1:29999",
      version = "9.9.9+git.abcdef00";
    await writeFile(pinPath(), origin);
    await writeFile(dest, "old");
    process.argv[1] = dest;
    const bytes = "complete fixture";
    const manifest = {
      version,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      bundle: `/cli/zack-${version}.mjs`,
    };
    const fetch = vi.fn(async (url: string) => {
      if (url.endsWith(".json")) return Response.json(manifest);
      expect(await readFile(dest, "utf8")).toBe("old");
      return new Response(bytes);
    });
    vi.stubGlobal("fetch", fetch);
    const claim = await executableClaim();
    try {
      await expect(update(origin, undefined, true)).rejects.toThrow(
        "already running",
      );
      expect(fetch).not.toHaveBeenCalled();
    } finally {
      claim?.close();
    }
    await Promise.all([update(origin), update(origin)]);
    expect(
      fetch.mock.calls.filter(([url]) => url.endsWith(".mjs")),
    ).toHaveLength(1);
    expect(await readFile(dest, "utf8")).toBe(bytes);
  } finally {
    process.argv[1] = argv;
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  }
});
