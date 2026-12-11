import { type Language, resolveLanguage, t } from "@zack/i18n";
import { z } from "zod";

const releaseFields = {
  version: z
    .string()
    .regex(/^[A-Za-z0-9][A-Za-z0-9.+-]{0,79}$/)
    .optional(),
  productVersion: z
    .string()
    .regex(/^[0-9]+\.[0-9]+\.[0-9]+$/)
    .optional(),
  date: z.iso.datetime().optional(),
};

const artifact = (suffix: ".zip" | ".tar.gz") =>
  z.object({
    ...releaseFields,
    file: z
      .string()
      .regex(/^[A-Za-z0-9][A-Za-z0-9._-]{0,159}$/)
      .refine((file) => file.endsWith(suffix)),
    sha256: z.string().regex(/^[a-f0-9]{64}$/),
    size: z.number().int().positive(),
  });

const manifestSchema = z.object({
  ...releaseFields,
  platforms: z.object({
    "macos-universal": artifact(".zip").optional(),
    "linux-x64": artifact(".tar.gz").optional(),
    "windows-x64": artifact(".zip").optional(),
  }),
});

/** GitHub serves release files through these hosts after a redirect. */
const githubAssetHosts = new Set([
  "release-assets.githubusercontent.com",
  "objects.githubusercontent.com",
]);
const githubRelease =
  /^\/([^/]+)\/([^/]+)\/releases\/(?:latest\/download|download\/[^/]+)\/[^/]+$/;

/** https://github.com/<owner>/<repo>/releases/(latest/download|download/<tag>)/<file> */
function githubReleaseFile(url: URL) {
  if (
    url.protocol !== "https:" ||
    url.hostname !== "github.com" ||
    url.port ||
    url.username ||
    url.password
  )
    return undefined;
  const match = githubRelease.exec(url.pathname);
  return match ? `${match[1]}/${match[2]}`.toLowerCase() : undefined;
}

/**
 * A GitHub release file answers with a redirect to the release it belongs to,
 * then to GitHub's asset storage. Only those hops are followed: HTTPS only,
 * within the same repository's releases, then to GitHub's asset hosts.
 */
export function releaseRedirectAllowed(from: URL, to: URL) {
  const repository = githubReleaseFile(from);
  if (!repository || to.protocol !== "https:" || to.port) return false;
  if (to.username || to.password) return false;
  if (to.hostname === "github.com") return githubReleaseFile(to) === repository;
  return githubAssetHosts.has(to.hostname);
}

const maxReleaseRedirects = 3;

/**
 * Fetches a release file. Any other server is fetched as before, refusing
 * redirects; a GitHub release URL follows its redirects as described above.
 */
async function fetchReleaseFile(url: URL, init: RequestInit) {
  if (!githubReleaseFile(url))
    return fetch(url, { ...init, redirect: "error" });
  let current = url;
  for (let hop = 0; ; hop++) {
    const response = await fetch(current, { ...init, redirect: "manual" });
    if (![301, 302, 303, 307, 308].includes(response.status)) return response;
    const next = URL.parse(response.headers.get("location") ?? "", current);
    if (
      !next ||
      hop >= maxReleaseRedirects ||
      !releaseRedirectAllowed(current, next)
    )
      throw new Error("Release redirect refused.");
    current = next;
  }
}

export async function desktopRelease() {
  const configured = process.env.ZACK_DOWNLOADS_URL?.trim();
  if (!configured) return null;
  const base = URL.parse(configured);
  if (
    !base ||
    (base.protocol !== "https:" &&
      !(
        process.env.NODE_ENV !== "production" &&
        base.protocol === "http:" &&
        ["localhost", "127.0.0.1", "[::1]"].includes(base.hostname)
      )) ||
    base.username ||
    base.password ||
    base.search ||
    base.hash
  )
    return null;
  if (!base.pathname.endsWith("/")) base.pathname += "/";

  try {
    const response = await fetchReleaseFile(new URL("latest.json", base), {
      cache: "no-cache",
      signal: AbortSignal.timeout(3000),
    });
    if (!response.ok) return null;
    const parsed = manifestSchema.safeParse(await response.json());
    if (!parsed.success) return null;
    const { platforms } = parsed.data;
    const link = (entry?: z.infer<ReturnType<typeof artifact>>) => {
      if (!entry) return undefined;
      const version =
        entry.productVersion ??
        entry.version ??
        parsed.data.productVersion ??
        parsed.data.version;
      const date = entry.date ?? parsed.data.date;
      if (!version || !date) return undefined;
      return {
        file: entry.file,
        sha256: entry.sha256,
        size: entry.size,
        version,
        date,
        url: new URL(entry.file, base).href,
      };
    };
    return {
      platforms: {
        "macos-universal": link(platforms["macos-universal"]),
        "linux-x64": link(platforms["linux-x64"]),
        "windows-x64": link(platforms["windows-x64"]),
      },
      origin: URL.parse(process.env.BETTER_AUTH_URL ?? "http://localhost:4310")
        ?.origin,
    };
  } catch {
    return null;
  }
}

const scriptHeaders = {
  "content-type": "text/plain; charset=utf-8",
  "cache-control": "no-store",
  "x-content-type-options": "nosniff",
};

function installerLanguage(request?: Request): Language {
  if (!request) return "en";
  let forced: string | null = null;
  try {
    forced = new URL(request.url).searchParams.get("lang");
  } catch {
    // Ignore malformed URLs and fall back to Accept-Language.
  }
  return resolveLanguage({
    forced,
    browser: request.headers.get("accept-language"),
  });
}

const escapePsSingle = (value: string) => value.replaceAll("'", "''");

/** The desktop app's identifier, as `apps/desktop/scripts/package.py` sets it. */
const appId = "io.github.duozokker.zack";

/**
 * Installations of an earlier identifier, for a server whose people have them:
 * `ZACK_CARRY_OVER_APP_ID` (their bundle and notification identifier) and
 * `ZACK_CARRY_OVER_WINDOWS_FOLDER` (their folder below `%LOCALAPPDATA%`, such as
 * `Programs/Example/Zack`). The installers take such an installation for Zack
 * and upgrade it where it is. Both values are written into scripts people run,
 * so a value with any other characters than these need is left out. This stays
 * as long as a server sets the variables.
 */
function carryOver() {
  const id = process.env.ZACK_CARRY_OVER_APP_ID?.trim();
  const folder = process.env.ZACK_CARRY_OVER_WINDOWS_FOLDER?.trim().replaceAll(
    "\\",
    "/",
  );
  const idOk =
    !!id &&
    id.length <= 255 &&
    id.toLowerCase() !== appId.toLowerCase() &&
    /^[A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)+$/.test(id);
  const folderOk =
    !!folder &&
    folder.length <= 200 &&
    /^[A-Za-z0-9][A-Za-z0-9._-]*(\/[A-Za-z0-9][A-Za-z0-9._-]*)*$/.test(folder);
  if (id && !idOk)
    console.warn(
      "ZACK_CARRY_OVER_APP_ID is not a reverse-DNS identifier other than the app's own; the installers ignore it.",
    );
  if (folder && !folderOk)
    console.warn(
      "ZACK_CARRY_OVER_WINDOWS_FOLDER is not a plain folder path below %LOCALAPPDATA%; the Windows installer ignores it.",
    );
  // Only the earlier identifier proves an executable in the earlier folder is Zack.
  return {
    appId: idOk ? id : undefined,
    windowsFolder: idOk && folderOk ? folder : undefined,
  };
}

export async function desktopInstaller(request?: Request) {
  const language = installerLanguage(request);
  const release = await desktopRelease();
  const mac = release?.platforms["macos-universal"];
  if (!mac)
    return new Response(`${t(language, "webAccess.installerNoMac")}\n`, {
      status: 404,
      headers: scriptHeaders,
    });
  // Escape every single quote before embedding a URL in the shell program.
  const quotedUrl = `'${mac.url.replaceAll("'", "'\\''")}'`;
  const ids = [appId, carryOver().appId].filter(Boolean).join("|");
  return new Response(
    `#!/bin/sh
set -eu

install_zack() {
  if [ "$(uname -s)" != Darwin ]; then
    echo "${t(language, "webAccess.installerMacOnly")}" >&2
    exit 1
  fi
  case "$(uname -m)" in
    arm64|x86_64) ;;
    *) echo "${t(language, "webAccess.installerUnsupportedArch")}" >&2; exit 1 ;;
  esac

  applications=/Applications
  if [ ! -w "$applications" ] || { [ -e "$applications/Zack.app" ] && [ ! -w "$applications/Zack.app" ]; }; then
    applications="$HOME/Applications"
    mkdir -p "$applications"
  fi
  destination="$applications/Zack.app"
  work="$(mktemp -d "$applications/.zack-install.XXXXXX")"
  cleanup() {
    if [ -e "$work/previous.app" ] && [ ! -e "$destination" ]; then
      if ! mv "$work/previous.app" "$destination"; then
        echo "${t(language, "webAccess.installerPreviousApp", { path: "$work/previous.app" })}" >&2
        return
      fi
    fi
    rm -rf "$work"
  }
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM

  curl -fsSL --retry 2 -o "$work/Zack.zip" ${quotedUrl}
  cd "$work"
  printf '%s  Zack.zip\\n' '${mac.sha256}' | /usr/bin/shasum -a 256 -c -
  ditto -x -k Zack.zip unpacked
  app="$work/unpacked/Zack.app"
  codesign --verify --strict "$app"
  if [ -e "$destination" ]; then
    id="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$destination/Contents/Info.plist")"
    case "$id" in
      ${ids}) ;;
      *)
        echo "${t(language, "webAccess.installerOtherApp", { path: "$destination" })}" >&2
        exit 1
        ;;
    esac
    mv "$destination" "$work/previous.app"
  fi
  mv "$app" "$destination"
  open "$destination"
}

install_zack
`,
    { headers: scriptHeaders },
  );
}

export async function windowsInstaller(request?: Request) {
  const language = installerLanguage(request);
  const release = await desktopRelease();
  const windows = release?.platforms["windows-x64"];
  if (!windows) {
    return new Response(`${t(language, "webAccess.installerNoWindows")}\n`, {
      status: 404,
      headers: scriptHeaders,
    });
  }
  const quotedUrl = `'${escapePsSingle(windows.url)}'`;
  const earlier = carryOver();
  const ids = [appId, earlier.appId]
    .filter(Boolean)
    .map((id) => `'${id}'`)
    .join(", ");
  // The app updates itself where it is installed, and its shortcuts point there:
  // an installation of an earlier identifier is upgraded in its folder.
  const upgradeEarlier = earlier.windowsFolder
    ? `
  $earlier = Join-Path $env:LOCALAPPDATA '${earlier.windowsFolder}'
  if (-not $hasZack -and (Test-Zack $earlier)) {
    $destination = $earlier
  }`
    : "";
  return new Response(
    `& {
  $ErrorActionPreference = 'Stop'

  if ($env:OS -ne 'Windows_NT' -or -not [Environment]::Is64BitOperatingSystem) {
    throw '${escapePsSingle(t(language, "webAccess.installerWinOnly"))}'
  }

  # A folder is replaced only if it provably holds Zack: neither it nor anything at its top
  # level is a link, and its Zack.exe carries one of Zack's identifiers (the build embeds no
  # version resource; every build has its identifier in the executable). Anything else there,
  # or a Zack.exe that can't be read, stops the installer before it moves anything.
  function Test-Zack([string]$dir) {
    if (-not (Test-Path -LiteralPath $dir)) { return $false }
    $text = $null
    try {
      $folder = Get-Item -LiteralPath $dir -Force
      $linked = @(@($folder) + @(Get-ChildItem -LiteralPath $dir -Force) |
        Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint })
      $exe = Join-Path $dir 'Zack.exe'
      if ($folder.PSIsContainer -and $linked.Count -eq 0 -and (Test-Path -LiteralPath $exe -PathType Leaf)) {
        $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe))
      }
    } catch {
      $text = $null
    }
    if (-not $text -or -not (@(${ids}) | Where-Object { $text.Contains($_) })) {
      throw ('${escapePsSingle(t(language, "webAccess.installerOtherApp", { path: "{0}" }))}' -f $dir)
    }
    return $true
  }

  $programs = Join-Path $env:LOCALAPPDATA 'Programs'
  $destination = Join-Path $programs 'Zack'
  $hasZack = Test-Zack $destination${upgradeEarlier}
  $work = Join-Path (Split-Path -Parent $destination) ('.zack-install-' + [Guid]::NewGuid().ToString('N'))
  $backup = Join-Path $work 'previous'
  New-Item -ItemType Directory -Force -Path $work | Out-Null

  try {
    $archive = Join-Path $work 'Zack.zip'
    Invoke-WebRequest -UseBasicParsing -Uri ${quotedUrl} -OutFile $archive
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne '${windows.sha256}') {
      throw '${escapePsSingle(t(language, "webAccess.installerChecksumMismatch"))}'
    }

    $unpacked = Join-Path $work 'unpacked'
    Expand-Archive -LiteralPath $archive -DestinationPath $unpacked
    $app = Join-Path $unpacked 'Zack'
    if (-not (Test-Path -LiteralPath (Join-Path $app 'Zack.exe') -PathType Leaf)) {
      throw '${escapePsSingle(t(language, "webAccess.installerMissingExe"))}'
    }

    # Checked again: the folder may have changed while the archive downloaded.
    if (Test-Zack $destination) {
      Move-Item -LiteralPath $destination -Destination $backup
    }
    Move-Item -LiteralPath $app -Destination $destination

    $exe = Join-Path $destination 'Zack.exe'
    $startMenu = [Environment]::GetFolderPath('Programs')
    if ($startMenu) {
      $shell = New-Object -ComObject WScript.Shell
      $shortcut = $shell.CreateShortcut((Join-Path $startMenu 'Zack.lnk'))
      $shortcut.TargetPath = $exe
      $shortcut.WorkingDirectory = $destination
      $shortcut.Save()
    }
    Start-Process -FilePath $exe -WorkingDirectory $destination
  } finally {
    if ((Test-Path -LiteralPath $backup) -and -not (Test-Path -LiteralPath $destination)) {
      Move-Item -LiteralPath $backup -Destination $destination
    }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
  }
}
`,
    { headers: scriptHeaders },
  );
}
