import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { desktopDownloadLabel } from "../lib/desktop-release";
import {
  desktopInstaller,
  desktopRelease,
  windowsInstaller,
} from "./desktop-downloads.server";

const mac = {
  file: "Zack-0.1.0-macos-universal.zip",
  size: 404,
  sha256: "ab".repeat(32),
  signature: "cd".repeat(64),
};
const manifest = {
  version: "0.1.0",
  date: "2026-12-08T10:00:00Z",
  platforms: { "macos-universal": mac },
};

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

describe("desktop downloads", () => {
  it("shows unpublished when the bucket is missing", async () => {
    vi.stubEnv("ZACK_DOWNLOADS_URL", "");
    expect(await desktopRelease()).toBeNull();
    expect((await desktopInstaller()).status).toBe(404);
    expect((await windowsInstaller()).status).toBe(404);
  });

  it("resolves release files under the configured prefix and serves a verified installer", async () => {
    vi.stubEnv("ZACK_DOWNLOADS_URL", "https://downloads.example/releases");
    const fetchManifest = vi.fn(async () => Response.json(manifest));
    vi.stubGlobal("fetch", fetchManifest);
    const release = await desktopRelease();
    expect(release?.platforms["windows-x64"]).toBeUndefined();
    expect(fetchManifest.mock.calls).toHaveLength(1);
    expect(fetchManifest).toHaveBeenCalledWith(
      new URL("https://downloads.example/releases/latest.json"),
      expect.objectContaining({ redirect: "error" }),
    );
    const installer = await desktopInstaller();
    expect(installer.status).toBe(200);
    const script = await installer.text();
    expect(script).toContain(
      `'https://downloads.example/releases/${mac.file}'`,
    );
    expect(script).toContain(`'${mac.sha256}' | /usr/bin/shasum`);
  });

  it("shows the product version separately from the updater version", async () => {
    vi.stubEnv("ZACK_DOWNLOADS_URL", "https://downloads.example/releases");
    vi.stubGlobal("fetch", async () =>
      Response.json({
        ...manifest,
        version: "0.1.42",
        productVersion: "0.5.0",
      }),
    );
    expect(
      (await desktopRelease())?.platforms["macos-universal"]?.version,
    ).toBe("0.5.0");
  });

  it("keeps the previous Mac download and only advertises builds published for a platform", async () => {
    vi.stubEnv("ZACK_DOWNLOADS_URL", "https://downloads.example/releases");
    const linux = {
      ...mac,
      file: "Zack-0.1.42-linux-x64.tar.gz",
      version: "0.1.42",
      productVersion: "0.5.0",
      date: "2026-12-09T10:00:00Z",
    };
    const windows = { ...linux, file: "Zack-0.1.42-windows-x64.zip" };
    const before = {
      platforms: {
        "macos-universal": {
          ...mac,
          version: manifest.version,
          date: manifest.date,
        },
        "linux-x64": linux,
        "windows-x64": windows,
      },
    };
    const fetchManifest = vi.fn(async () => Response.json(before));
    vi.stubGlobal("fetch", fetchManifest);

    const linuxBuild = (await desktopRelease())?.platforms["linux-x64"];
    expect(linuxBuild).toMatchObject({
      version: "0.5.0",
      date: linux.date,
      url: `https://downloads.example/releases/${linux.file}`,
    });
    expect(desktopDownloadLabel(linuxBuild?.version, "de")).toBe(
      "Desktop-App herunterladen · 0.5.0",
    );
    const macBuild = (await desktopRelease())?.platforms["macos-universal"];
    expect(desktopDownloadLabel(macBuild?.version, "de")).toBe(
      "Desktop-App herunterladen · 0.1.0",
    );
    expect(desktopDownloadLabel(macBuild?.version, "en")).toBe(
      "Get the desktop app · 0.1.0",
    );
    expect(await (await desktopInstaller()).text()).toContain(
      "This installer is for macOS.",
    );
    expect(
      await (
        await desktopInstaller(
          new Request("https://zack.example/install-app.sh?lang=de"),
        )
      ).text(),
    ).toContain("Dieser Installer ist für macOS.");
    expect(await (await desktopInstaller()).text()).toContain(mac.file);

    const nextMac = {
      ...linux,
      file: "Zack-0.1.43-macos-universal.zip",
      version: "0.1.43",
    };
    fetchManifest.mockImplementation(async () =>
      Response.json({
        platforms: { ...before.platforms, "macos-universal": nextMac },
      }),
    );
    expect(
      (await desktopRelease())?.platforms["macos-universal"]?.version,
    ).toBe("0.5.0");
    expect(await (await desktopInstaller()).text()).toContain(nextMac.file);
    expect((await desktopRelease())?.platforms["linux-x64"]).toEqual(
      linuxBuild,
    );
  });

  it("uses the Windows archive and verifies it before installing Zack.exe", async () => {
    vi.stubEnv("ZACK_DOWNLOADS_URL", "https://downloads.example/releases");
    const windows = { ...mac, file: "Zack-0.1.0-windows-x64.zip" };
    vi.stubGlobal("fetch", async () =>
      Response.json({
        ...manifest,
        platforms: { "windows-x64": windows },
      }),
    );
    expect((await desktopInstaller()).status).toBe(404);
    const installer = await windowsInstaller();
    expect(installer.status).toBe(200);
    const script = await installer.text();
    expect(script).toContain(
      `'https://downloads.example/releases/${windows.file}'`,
    );
    expect(script).toContain(`-ne '${windows.sha256}'`);
    expect(script.indexOf("Get-FileHash")).toBeLessThan(
      script.indexOf("Expand-Archive"),
    );
  });

  it.each(["../Zack.zip", "https://other.example/Zack.zip", "Zack';foo.zip"])(
    "rejects a manifest file outside the release filename format (%s)",
    async (file) => {
      vi.stubEnv("ZACK_DOWNLOADS_URL", "https://downloads.example");
      vi.stubGlobal("fetch", async () =>
        Response.json({
          ...manifest,
          platforms: { "macos-universal": { ...mac, file } },
        }),
      );
      expect(await desktopRelease()).toBeNull();
      expect((await desktopInstaller()).status).toBe(404);
    },
  );
});

describe("desktop downloads from GitHub Releases", () => {
  // A local server stands in for github.com and its asset host: requests keep
  // their real URLs and redirect mode, and are only delivered to this server.
  type Route = { status: number; location?: string; body?: unknown };
  let server: Server | undefined;
  const seen: string[] = [];
  const realFetch = globalThis.fetch;

  async function standIn(routes: Record<string, Route>) {
    seen.length = 0;
    server = createServer((request, response) => {
      const url = `https://${request.headers["x-stand-in-host"]}${request.url}`;
      seen.push(url);
      const route = routes[url];
      if (!route) {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(route.status, {
        ...(route.location ? { location: route.location } : {}),
        "content-type": "application/json",
      });
      response.end(route.body ? JSON.stringify(route.body) : "");
    });
    await new Promise<void>((done) => server?.listen(0, "127.0.0.1", done));
    const { port } = server.address() as AddressInfo;
    vi.stubGlobal("fetch", (input: URL | string, init?: RequestInit) => {
      const url = new URL(String(input));
      return realFetch(`http://127.0.0.1:${port}${url.pathname}${url.search}`, {
        ...init,
        headers: { ...init?.headers, "x-stand-in-host": url.host },
      });
    });
  }

  afterEach(async () => {
    await new Promise((done) => server?.close(done) ?? done(undefined));
    server = undefined;
  });

  const latest =
    "https://github.com/duozokker/zack/releases/latest/download/latest.json";
  const tagged =
    "https://github.com/duozokker/zack/releases/download/desktop-v0.1.0/latest.json";
  const asset =
    "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sig=x";

  it("follows GitHub's two redirects to the release asset", async () => {
    vi.stubEnv(
      "ZACK_DOWNLOADS_URL",
      "https://github.com/duozokker/zack/releases/latest/download",
    );
    await standIn({
      [latest]: { status: 302, location: tagged },
      [tagged]: { status: 302, location: asset },
      [asset]: { status: 200, body: manifest },
    });
    const release = await desktopRelease();
    expect(seen).toEqual([latest, tagged, asset]);
    expect(release?.platforms["macos-universal"]?.url).toBe(
      `https://github.com/duozokker/zack/releases/latest/download/${mac.file}`,
    );
  });

  const hop = (n: number) =>
    `https://github.com/duozokker/zack/releases/download/v${n}/latest.json`;
  const other = "https://downloads.example/releases/latest.json";
  // Each row's last location serves a valid manifest, so following it would succeed.
  const redirect = (from: string, location: string): Record<string, Route> => ({
    [from]: { status: 302, location },
    [location]: { status: 200, body: manifest },
  });
  it.each<[string, Record<string, Route>, string[]]>([
    [
      "to another host",
      redirect(latest, "https://downloads.evil.example/latest.json"),
      [latest],
    ],
    [
      "to plain HTTP",
      redirect(latest, asset.replace("https:", "http:")),
      [latest],
    ],
    [
      "to another repository's releases",
      redirect(
        latest,
        "https://github.com/duozokker/zack-fixture/releases/download/v1/latest.json",
      ),
      [latest],
    ],
    [
      "to a port on the asset host",
      redirect(latest, asset.replace(".com/", ".com:8443/")),
      [latest],
    ],
    [
      "from the asset host",
      {
        ...redirect(asset, `${asset}&again`),
        [latest]: { status: 302, location: asset },
      },
      [latest, asset],
    ],
    [
      "after three hops",
      {
        ...redirect(hop(3), asset),
        [latest]: { status: 302, location: hop(1) },
        [hop(1)]: { status: 302, location: hop(2) },
        [hop(2)]: { status: 302, location: hop(3) },
      },
      [latest, hop(1), hop(2), hop(3)],
    ],
    [
      "on any other server",
      redirect(other, "https://downloads.example/elsewhere/latest.json"),
      [other],
    ],
  ])("refuses a redirect %s", async (_, routes, expected) => {
    vi.stubEnv(
      "ZACK_DOWNLOADS_URL",
      expected[0] === other
        ? "https://downloads.example/releases"
        : "https://github.com/duozokker/zack/releases/latest/download",
    );
    await standIn(routes);
    expect(await desktopRelease()).toBeNull();
    expect(seen).toEqual(expected);
  });
});

// The installers run here against stand-ins for the network and the system
// tools, in a throwaway home, to check what they do with what is already
// installed. `before` is an invented earlier identifier and Windows folder, as
// a server with such installations configures them.
describe("desktop installers with an existing installation", () => {
  const newId = "io.github.duozokker.zack";
  const before = {
    id: "de.farnquadrat.zack",
    folder: "Programs/Farnquadrat/Zack",
    vendor: "Farnquadrat",
  };
  const homes: string[] = [];

  function carryOver(id = before.id, folder = before.folder) {
    vi.stubEnv("ZACK_CARRY_OVER_APP_ID", id);
    vi.stubEnv("ZACK_CARRY_OVER_WINDOWS_FOLDER", folder);
  }

  afterEach(() => {
    for (const home of homes.splice(0))
      rmSync(home, { recursive: true, force: true });
  });

  function home() {
    const path = mkdtempSync(join(tmpdir(), "zack-installer-"));
    homes.push(path);
    return path;
  }

  function stub(dir: string, name: string, body: string) {
    writeFileSync(join(dir, name), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  }

  async function serve(archive: string, platform: string, file: string) {
    const sha256 = createHash("sha256")
      .update(readFileSync(archive))
      .digest("hex");
    vi.stubEnv("ZACK_DOWNLOADS_URL", "https://downloads.example/releases");
    vi.stubGlobal("fetch", async () =>
      Response.json({
        ...manifest,
        platforms: { [platform]: { ...mac, file, sha256 } },
      }),
    );
  }

  /** A Zack.app whose Info.plist stand-in holds just its identifier. */
  function bundle(at: string, id: string, build: string) {
    mkdirSync(join(at, "Contents/MacOS"), { recursive: true });
    writeFileSync(join(at, "Contents/Info.plist"), id);
    writeFileSync(join(at, "Contents/MacOS/zack-desktop"), build);
  }

  async function installMac(existing?: string) {
    const root = home();
    const bin = join(root, "bin");
    mkdirSync(bin);
    stub(bin, "uname", '[ "$1" = -s ] && echo Darwin || echo arm64');
    stub(bin, "curl", 'cp "$ZACK_TEST_ARCHIVE" "$5"');
    stub(bin, "shasum", 'shift 2; exec sha256sum "$@"');
    stub(bin, "ditto", 'mkdir -p "$4" && tar -xf "$3" -C "$4"');
    stub(bin, "codesign", "exit 0");
    stub(bin, "plistbuddy", 'cat "$3"');
    stub(bin, "open", 'echo "$1" >> "$HOME/opened"');
    const release = join(root, "release");
    bundle(join(release, "Zack.app"), newId, "new");
    const archive = join(root, "Zack.tar");
    execFileSync("tar", ["-cf", archive, "-C", release, "Zack.app"]);
    const app = join(root, "Applications/Zack.app");
    if (existing) bundle(app, existing, "installed");
    await serve(archive, "macos-universal", mac.file);
    const script = (await (await desktopInstaller()).text())
      .replace(
        "applications=/Applications",
        'applications="$HOME/Applications"',
      )
      .replace("/usr/libexec/PlistBuddy", "plistbuddy")
      .replace("/usr/bin/shasum", "shasum");
    const run = spawnSync("sh", ["-c", script], {
      env: {
        PATH: `${bin}:/usr/bin:/bin`,
        HOME: root,
        ZACK_TEST_ARCHIVE: archive,
      },
      encoding: "utf8",
    });
    const read = (path: string) =>
      existsSync(join(app, path)) ? readFileSync(join(app, path), "utf8") : "";
    return {
      status: run.status,
      stderr: run.stderr,
      id: read("Contents/Info.plist"),
      build: read("Contents/MacOS/zack-desktop"),
      opened: existsSync(join(root, "opened")),
      left: readdirSync(join(root, "Applications")),
    };
  }

  it.each([
    ["nothing", undefined],
    ["Zack", newId],
    ["Zack of the earlier identifier", before.id],
  ])("installs the Mac app over %s", async (_, existing) => {
    carryOver();
    const result = await installMac(existing);
    expect(result).toMatchObject({ status: 0, id: newId, build: "new" });
    expect(result.opened).toBe(true);
    expect(result.left).toEqual(["Zack.app"]);
  });

  it("leaves another app at the Mac destination alone", async () => {
    carryOver();
    const result = await installMac("com.example.other");
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("Another app is already at");
    expect(result).toMatchObject({
      id: "com.example.other",
      build: "installed",
    });
    expect(result.opened).toBe(false);
    expect(result.left).toEqual(["Zack.app"]);
  });

  // Not on Windows: the script would write its shortcut into the real Start menu.
  const pwsh =
    process.platform !== "win32" &&
    spawnSync("pwsh", ["-NoProfile", "-Command", "exit 0"]).status === 0;

  /** Builds stand in as "<build>\0<identifier the executable carries>". */
  async function installWindows(existing: {
    current?: string;
    earlier?: string;
    foreign?: "current" | "earlier";
    other?: boolean;
    linked?: "folder" | "inside";
  }) {
    const root = home();
    const programs = join(root, "AppData/Programs");
    const current = join(programs, "Zack");
    const earlier = join(root, "AppData", before.folder);
    const exe = (dir: string, build: string, id: string) => {
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, "Zack.exe"), `${build}\0${id}`);
    };
    if (existing.current) exe(current, existing.current, newId);
    if (existing.earlier) exe(earlier, existing.earlier, before.id);
    if (existing.foreign === "current")
      exe(current, "foreign", "com.example.other");
    if (existing.foreign === "earlier")
      exe(earlier, "foreign", "com.example.other");
    if (existing.other) {
      mkdirSync(current, { recursive: true });
      writeFileSync(join(current, "notes.txt"), "someone else's");
    }
    if (existing.linked) {
      const elsewhere = join(root, "elsewhere");
      exe(elsewhere, "installed", newId);
      mkdirSync(programs, { recursive: true });
      if (existing.linked === "folder") symlinkSync(elsewhere, current);
      else {
        exe(current, "installed", newId);
        symlinkSync(elsewhere, join(current, "data"));
      }
    }
    exe(join(root, "release/Zack"), "new", newId);
    const archive = join(root, "Zack.zip");
    execFileSync("pwsh", [
      "-NoProfile",
      "-Command",
      `Compress-Archive -Path '${join(root, "release/Zack")}' -DestinationPath '${archive}'`,
    ]);
    await serve(archive, "windows-x64", "Zack-0.1.0-windows-x64.zip");
    // Functions take precedence over cmdlets: the download and the launch are stand-ins.
    const prelude = `
$env:OS = 'Windows_NT'
$env:LOCALAPPDATA = '${join(root, "AppData")}'
function Invoke-WebRequest { param([switch]$UseBasicParsing, $Uri, $OutFile) Copy-Item -LiteralPath '${archive}' -Destination $OutFile }
function Start-Process { param($FilePath, $WorkingDirectory) Add-Content -LiteralPath '${join(root, "started")}' -Value $FilePath }
`;
    const script = join(root, "install.ps1");
    writeFileSync(script, prelude + (await (await windowsInstaller()).text()));
    const run = spawnSync(
      "pwsh",
      ["-NoProfile", "-NonInteractive", "-File", script],
      {
        env: { PATH: process.env.PATH, HOME: root },
        encoding: "utf8",
      },
    );
    const build = (dir: string) =>
      existsSync(join(dir, "Zack.exe"))
        ? readFileSync(join(dir, "Zack.exe"), "utf8").split("\0")[0]
        : undefined;
    return {
      status: run.status,
      stderr: run.stderr,
      current: build(current),
      earlier: build(earlier),
      started: existsSync(join(root, "started"))
        ? readFileSync(join(root, "started"), "utf8").trim()
        : undefined,
      programs: readdirSync(programs).sort(),
      paths: { current, earlier },
    };
  }

  it.skipIf(!pwsh)(
    "installs a fresh Windows app in Programs/Zack",
    async () => {
      carryOver();
      const result = await installWindows({});
      expect(result).toMatchObject({
        status: 0,
        current: "new",
        earlier: undefined,
      });
      expect(result.started).toBe(join(result.paths.current, "Zack.exe"));
      expect(result.programs).toEqual(["Zack"]);
    },
  );

  it.skipIf(!pwsh)(
    "upgrades a Windows app of the earlier identifier where it is",
    async () => {
      carryOver();
      const result = await installWindows({ earlier: "installed" });
      expect(result).toMatchObject({
        status: 0,
        earlier: "new",
        current: undefined,
      });
      expect(result.started).toBe(join(result.paths.earlier, "Zack.exe"));
      expect(result.programs).toEqual([before.vendor]);
      expect(readdirSync(join(result.paths.earlier, ".."))).toEqual(["Zack"]);
    },
  );

  it.skipIf(!pwsh)(
    "prefers Programs/Zack when both Windows folders hold the app",
    async () => {
      carryOver();
      const result = await installWindows({
        current: "installed",
        earlier: "kept",
      });
      expect(result).toMatchObject({
        status: 0,
        current: "new",
        earlier: "kept",
      });
      expect(result.programs).toEqual([before.vendor, "Zack"]);
    },
  );

  it.skipIf(!pwsh)(
    "refuses a Programs/Zack folder that holds no Zack.exe",
    async () => {
      carryOver();
      const result = await installWindows({ other: true });
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain("Another app is already at");
      expect(result.current).toBeUndefined();
      expect(readdirSync(result.paths.current)).toEqual(["notes.txt"]);
      expect(result.programs).toEqual(["Zack"]);
    },
  );

  it.skipIf(!pwsh).each(["current", "earlier"] as const)(
    "refuses a foreign Zack.exe in the %s Windows folder and moves nothing",
    async (folder) => {
      carryOver();
      const result = await installWindows({ foreign: folder });
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain("Another app is already at");
      expect(result[folder]).toBe("foreign");
      expect(result.started).toBeUndefined();
      expect(result.programs).toEqual([
        folder === "current" ? "Zack" : before.vendor,
      ]);
      expect(
        readdirSync(join(result.paths[folder], "..")).filter((name) =>
          name.startsWith(".zack-install-"),
        ),
      ).toEqual([]);
    },
  );

  it.skipIf(!pwsh).each(["folder", "inside"] as const)(
    "refuses a Windows folder that is or holds a link (%s)",
    async (linked) => {
      carryOver();
      const result = await installWindows({ linked });
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain("Another app is already at");
      expect(result.current).toBe("installed");
      expect(result.started).toBeUndefined();
      expect(result.programs).toEqual(["Zack"]);
    },
  );

  it("knows only the app's own identifier without the server variables", async () => {
    const mac = await installMac(before.id);
    expect(mac.status).toBe(1);
    expect(mac).toMatchObject({ id: before.id, build: "installed" });
    const script = await (await windowsInstaller()).text();
    expect(script).not.toContain("$earlier");
    expect(script).not.toContain(before.id);
  });

  it("refuses the app's own identifier in another case as the earlier one", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    carryOver("IO.GitHub.Duozokker.ZACK");
    const archive = join(home(), "Zack.zip");
    writeFileSync(archive, "archive");
    await serve(archive, "macos-universal", mac.file);
    const macScript = await (await desktopInstaller()).text();
    await serve(archive, "windows-x64", "Zack-0.1.0-windows-x64.zip");
    const windowsScript = await (await windowsInstaller()).text();
    for (const script of [macScript, windowsScript]) {
      expect(script).toContain(newId);
      expect(script).not.toMatch(/IO\.GitHub/);
    }
    expect(windowsScript).not.toContain("$earlier");
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("ZACK_CARRY_OVER_APP_ID"),
    );
    warn.mockRestore();
  });

  it.skipIf(!pwsh)(
    "installs beside an earlier Windows folder it was not told about",
    async () => {
      const result = await installWindows({ earlier: "installed" });
      expect(result).toMatchObject({
        status: 0,
        current: "new",
        earlier: "installed",
      });
    },
  );

  // Each would run code of its own if it reached the script.
  const injected = {
    id: 'de.x.zack|*) touch "$HOME/pwned" ;; x',
    folder: "Programs/X'; New-Item -Path $HOME/pwned; '",
  };

  it("leaves out values that are not an identifier or a plain folder", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    carryOver(injected.id, injected.folder);
    const result = await installMac("com.example.other");
    expect(result.status).toBe(1);
    expect(result.id).toBe("com.example.other");
    const mac = await (await desktopInstaller()).text();
    const windows = await (await windowsInstaller()).text();
    expect(mac).not.toContain("pwned");
    expect(windows).not.toContain("pwned");
    expect(windows).not.toContain("$earlier");
    for (const [id, folder] of [
      [newId, "Programs/Zack"],
      ["zack", "C:/Programs/Zack"],
      ["de.x.zack$(id)", "../Programs/Zack"],
      ["de.x.zack`id`", "Programs/Old Zack"],
    ]) {
      carryOver(id, folder);
      const text = await (await windowsInstaller()).text();
      if (folder !== "Programs/Zack") expect(text).not.toContain("$earlier");
    }
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("ZACK_CARRY_OVER_APP_ID"),
    );
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("ZACK_CARRY_OVER_WINDOWS_FOLDER"),
    );
    warn.mockRestore();
  });
});
